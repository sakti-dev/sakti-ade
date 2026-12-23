//! Role-local bindings supplement the shared workspace catalog.
//! The agent can propose a dirty commit; it cannot grant confirmation.
use super::{PendingDirtyCommit, ReadyPayload, git};
use crate::{
    db::{self, activity::Scope},
    harnesses::{
        Harnesses,
        toolkits::{
            codemode::{
                approvals::{ApprovalBroker, ApprovalContext},
                catalog::provider_list_doc,
                declarations::ToolDoc,
                port::{CodemodePortConfig, run_codemode_subagent},
                roles::CodemodeRole,
                supervisor::{DomainDispatcher, Supervisor, SupervisorEvents, WriteLeaseFuture},
            },
            workspace::paths::PathPolicy,
        },
    },
    lifecycle_contract::PermissionMode,
    projects::{git::GitCheckout, workflow_skills},
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{AgentSelection, ToolActivity, ToolStatus};
use sakti_runtime_contract::prompts::tools as tool_prompts;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;
use uuid::Uuid;

pub(super) const ROLE: CodemodeRole = CodemodeRole::ProjectOnboarding;
const NAMES: [&str; 7] = [
    "skill.read",
    "skill.list",
    "provider.list",
    "subagent.run",
    "onboarding.main_status",
    "onboarding.commit_existing_changes",
    "onboarding.ready",
];

#[derive(Clone, Debug)]
pub(super) enum Decision {
    Ready(Box<ReadyPayload>),
    Dirty(PendingDirtyCommit),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CheckoutIds {
    pub main: (u64, u64),
    pub common: (u64, u64),
    pub draft: (u64, u64),
}

impl CheckoutIds {
    pub(super) fn read(repo: &GitCheckout, draft: &Path) -> super::Result<Self> {
        Ok(Self {
            main: super::worktree_identity(&repo.root)?,
            common: super::worktree_identity(&repo.common_dir)?,
            draft: super::worktree_identity(draft)?,
        })
    }
}

#[derive(Clone)]
pub(super) struct OnboardingDispatcher {
    pub permission_mode: PermissionMode,
    pub draft_workflow_skills: Option<[Vec<String>; 4]>,
    pub host: Harnesses,
    pub supervisor: Supervisor,
    pub mission: String,
    pub turn: String,
    pub selection: AgentSelection,
    pub policy: Arc<PathPolicy>,
    pub repo: GitCheckout,
    pub checkout_ids: CheckoutIds,
    pub base: String,
    pub branch: String,
    pub decision: Arc<OnceLock<Decision>>,
    pub inspected_repo: Arc<AtomicBool>,
    pub review_rejection: Arc<Mutex<Option<String>>>,
}

fn inspected(name: &str, path: Option<&str>) -> bool {
    (matches!(name, "read" | "ls" | "find" | "grep")
        || name.starts_with("git.")
        || name.starts_with("git_")
        || name.starts_with("codedb.")
        || name.starts_with("codedb_"))
        && !path.is_some_and(|p| Path::new(p).is_absolute())
}
impl SupervisorEvents for OnboardingDispatcher {
    fn on_tool_finished(&self, t: ToolActivity) {
        if t.status == ToolStatus::Completed
            && t.project.as_deref().is_some_and(|id| {
                id == self.policy.projects[0].project_id || id == self.policy.projects[0].name
            })
            && t.name
                .as_deref()
                .is_some_and(|n| inspected(n, t.path.as_deref()))
        {
            self.inspected_repo.store(true, Ordering::Release);
        }
    }
}
async fn prior_inspection(
    c: &mut SqliteConnection,
    mission: &str,
    project: &str,
    project_name: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM conversation_tool_calls t JOIN codemode_runs r
        ON r.script_id=t.parent_script_id AND r.scope=t.scope AND r.turn_id=t.turn_id
        WHERE t.scope='onboarding' AND r.conversation_id=?1 AND t.project IN (?2,?3) AND t.failed=0
        AND (t.path IS NULL OR substr(t.path,1,1)!='/')
        AND (t.name IN ('read','ls','find','grep') OR t.name GLOB 'git.*' OR t.name GLOB 'git_*' OR t.name GLOB 'codedb.*' OR t.name GLOB 'codedb_*'))",
    )
    .bind(mission)
    .bind(project)
    .bind(project_name)
    .fetch_one(c)
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadyArgs {
    summary: String,
    captain_handoff: String,
    workflow_skills: Option<[Vec<String>; 4]>,
    #[serde(default)]
    allow_no_changes: bool,
    #[serde(default)]
    validate_only: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirtyArgs {
    message: String,
}

fn reject(reason: &str) -> Value {
    json!({"code": "precondition_failed", "reason": reason })
}

fn reject_review(reason: &str) -> Value {
    json!({"ready": false, "status": "rejected", "code": "precondition_failed", "reason": reason})
}

fn review_already_decided(decision: &Decision) -> Value {
    match decision {
        Decision::Ready(_) => json!({
            "ready": false,
            "status": "already_staged",
            "code": "precondition_failed",
            "reason": "A review was already staged this turn. This call did not replace it. To revise it, wait for the next user message."
        }),
        Decision::Dirty(_) => reject_review(
            "A main-checkout commit proposal was already staged this turn. Wait for the user to resolve it before staging a review.",
        ),
    }
}

impl OnboardingDispatcher {
    pub(super) fn config(&self) -> CodemodePortConfig {
        CodemodePortConfig {
            scope: Scope::Onboarding,
            conversation_id: self.mission.clone(),
            turn_id: self.turn.clone(),
            policy: self.policy.clone(),
            registry: Arc::default(),
            domain: Some(Arc::new(self.clone())),
            index: None,
            events: Arc::new(self.clone()),
            supervisor: self.supervisor.clone(),
        }
    }
    async fn db(&self) -> Result<SqliteConnection, String> {
        db::connect_sqlite(
            &self.policy.host_data_dir.join("host.sqlite3"),
            db::Policy::Observation,
        )
        .await
        .map_err(|_| "Onboarding store unavailable".into())
    }
    async fn check_grant(
        &self,
        c: &mut SqliteConnection,
        project_id: &str,
        cancel: &watch::Receiver<bool>,
    ) -> Result<(), String> {
        if *cancel.borrow() {
            return Err("Onboarding turn stopped".into());
        }
        let root = self.repo.root.to_str().ok_or("Invalid checkout identity")?;
        let common = self
            .repo
            .common_dir
            .to_str()
            .ok_or("Invalid checkout identity")?;
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM onboarding_missions m JOIN project_onboarding o USING(project_id)
              JOIN projects p USING(project_id)
              WHERE m.mission_id=?1 AND m.project_id=?2 AND json_extract(o.document,'$.attempt')=?3
                AND p.root_path=?4 AND p.common_dir=?5
                AND json_extract(o.document,'$.state')='running' AND coalesce(json_extract(o.document,'$.stop_requested'),0)=0)",
        )
        .bind(&self.mission)
        .bind(project_id)
        .bind(&self.turn)
        .bind(root)
        .bind(common)
        .fetch_one(c)
        .await
        .map_err(|_| "Cannot verify onboarding turn")?;
        if !current {
            return Err("Onboarding grant is no longer current".into());
        }
        Ok(())
    }
    async fn check_checkout(&self, worktree_root: &Path) -> Result<(GitCheckout, String), String> {
        let repo = self.repo.clone();
        let checkout_ids = self.checkout_ids;
        let base = self.base.clone();
        let worktree_root = worktree_root.to_owned();
        tokio::task::spawn_blocking(move || {
            // Never follow a replacement registration. Resolve only the pinned
            // root, with the same inode tuple used by this turn’s authority.
            if CheckoutIds::read(&repo, &worktree_root).ok() != Some(checkout_ids) {
                return Err("The registered onboarding checkout changed".into());
            }
            let main = crate::projects::git::checkout(&repo.root)
                .map_err(|_| "Main checkout unavailable")?;
            if main.root != repo.root
                || main.common_dir != repo.common_dir
                || !git::identify(&main, &worktree_root).is_ok_and(|draft| draft.commit == base)
            {
                return Err("The registered onboarding checkout changed".into());
            }
            let branch = git::branch(&main).map_err(|_| "Main branch unavailable")?;
            Ok((main, branch))
        })
        .await
        .map_err(|_| "Onboarding check interrupted".to_owned())?
    }
    async fn main_status(
        &self,
        c: &mut SqliteConnection,
        args: &Value,
        cancel: &watch::Receiver<bool>,
    ) -> Result<Value, String> {
        if !args.as_object().is_some_and(serde_json::Map::is_empty) {
            return Ok(reject("Expected an empty object."));
        }
        let [mount] = self.policy.projects.as_slice() else {
            return Err("Expected one onboarding Project".into());
        };
        self.check_grant(&mut *c, &mount.project_id, cancel).await?;
        let (main, branch) = self.check_checkout(&mount.worktree_root).await?;
        let main_for_changes = main.clone();
        let changes = tokio::task::spawn_blocking(move || {
            git::changes(&main_for_changes).map_err(|_| "Cannot inspect main checkout changes")
        })
        .await
        .map_err(|_| "Onboarding check interrupted".to_owned())??;
        self.check_grant(&mut *c, &mount.project_id, cancel).await?;
        let (after, after_branch) = self.check_checkout(&mount.worktree_root).await?;
        if after.commit != main.commit || after_branch != branch || *cancel.borrow() {
            return Err("Onboarding turn or main checkout changed during inspection".into());
        }
        let mut truncated = changes.entries.len() > 32;
        let mut entries = Vec::new();
        for entry in changes.entries.iter().take(32) {
            let path = entry.get(3..).ok_or("Invalid checkout status")?;
            if path.is_empty()
                || !Path::new(path)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Invalid checkout status".into());
            }
            let mut chars = entry.chars();
            entries.push(chars.by_ref().take(240).collect::<String>());
            truncated |= chars.next().is_some();
        }
        Ok(
            json!({"branch": branch, "main_head": main.commit, "dirty_count": changes.entries.len(),
            "dirty_entries": entries, "truncated": truncated}),
        )
    }

    async fn next(
        &self,
        name: &str,
        args: Value,
        cancel: &watch::Receiver<bool>,
    ) -> Result<Value, String> {
        if *cancel.borrow() {
            return Err("Onboarding turn stopped".into());
        }
        let mut c = self.db().await?;
        let reviewing = name == "onboarding.ready";
        if let Some(decision) = self.decision.get() {
            return Ok(if reviewing {
                review_already_decided(decision)
            } else {
                reject("A transition or dirty-commit proposal was already recorded this turn.")
            });
        }
        if name == "onboarding.main_status" {
            return self.main_status(&mut c, &args, cancel).await;
        }
        let mount = &self.policy.projects[0];
        let path = &mount.worktree_root;
        let verify_repo = self.repo.clone();
        let verify_path = path.clone();
        let verify_base = self.base.clone();
        let main = tokio::task::spawn_blocking(move || {
            let main = crate::projects::git::checkout(&verify_repo.root)
                .map_err(|_| "Main checkout unavailable")?;
            let valid = main.root == verify_repo.root
                && main.common_dir == verify_repo.common_dir
                && git::identify(&main, &verify_path).is_ok_and(|t| t.commit == verify_base);
            Ok::<_, String>(valid.then_some(main))
        })
        .await
        .map_err(|_| "Onboarding check interrupted".to_owned())??;
        let Some(main) = main else {
            let reject = if reviewing { reject_review } else { reject };
            return Ok(reject("The pinned onboarding worktree changed."));
        };
        let (decision, result) = match name {
            "onboarding.commit_existing_changes" => {
                let Ok(a) = serde_json::from_value::<DirtyArgs>(args) else {
                    return Ok(reject("Expected { message: string }."));
                };
                let message = a.message.trim().to_owned();
                if message.is_empty() || message.len() > 2048 || message.contains('\0') {
                    return Ok(reject(
                        "Supply a meaningful commit message of at most 2048 bytes.",
                    ));
                }
                let base = self.base.clone();
                let branch = self.branch.clone();
                let path = path.clone();
                let notice = tokio::task::spawn_blocking(move || {
                    if main.commit != base
                        || !git::branch(&main).is_ok_and(|b| b == branch)
                        || !git::pristine(&path).unwrap_or(false)
                    {
                        return Ok::<_, String>(Err(
                            "Main must still match the base and the draft must be clean before proposing a dirty commit.",
                        ));
                    }
                    let notice =
                        git::changes(&main).map_err(|_| "Cannot inspect main checkout changes")?;
                    if !notice.can_commit || notice.entries.is_empty() {
                        return Ok(Err("There are no safely committable existing changes."));
                    }
                    Ok(Ok(notice))
                })
                .await
                .map_err(|_| "Onboarding check interrupted".to_owned())??;
                let notice = match notice {
                    Ok(notice) => notice,
                    Err(reason) => return Ok(reject(reason)),
                };
                let result = json!({"pending_confirmation": true, "message": message, "dirty_entries": notice.entries });
                (
                    Decision::Dirty(PendingDirtyCommit {
                        id: Uuid::new_v4().to_string(),
                        message,
                        notice,
                        authorized_oid: None,
                    }),
                    result,
                )
            }
            "onboarding.ready" => {
                let Ok(a) = serde_json::from_value::<ReadyArgs>(args) else {
                    return Ok(reject_review(
                        "Supply summary, captain_handoff and four workflow_skills lists in Captain, Specify, Build, Verify order. allow_no_changes and validate_only are optional booleans.",
                    ));
                };
                let pending_dirty_commit: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM project_onboarding WHERE project_id=?
                     AND json_extract(document,'$.pending_dirty_commit') IS NOT NULL)",
                )
                .bind(&mount.project_id)
                .fetch_one(&mut c)
                .await
                .map_err(|_| "Cannot verify the previous onboarding commit proposal")?;
                if pending_dirty_commit {
                    return Ok(reject_review(
                        "The user must resolve the pending main-checkout commit proposal before a review can be staged.",
                    ));
                }
                if a.summary.trim().is_empty() || a.summary.contains('\0') || a.summary.len() > 8192
                {
                    return Ok(reject_review(
                        "Provide a nonempty summary of at most 8192 bytes.",
                    ));
                }
                if a.captain_handoff.trim().is_empty()
                    || a.captain_handoff.contains('\0')
                    || a.captain_handoff.len() > 16_384
                {
                    return Ok(reject_review(
                        "captain_handoff must be nonempty and at most 16384 UTF-8 bytes.",
                    ));
                }
                if !self.inspected_repo.load(Ordering::Acquire)
                    && !prior_inspection(&mut c, &self.mission, &mount.project_id, &mount.name)
                        .await
                        .map_err(|_| "Cannot verify inspection history")?
                {
                    return Ok(reject_review(
                        "Inspect this repository with a workspace read, search, Git or CodeDB call first.",
                    ));
                }
                let diff_path = path.clone();
                let diff_base = self.base.clone();
                let inspected = tokio::task::spawn_blocking(move || {
                    let Ok(diff) = git::worktree_diff(&diff_path, &diff_base) else {
                        return Err(
                            "Cannot freeze a complete review of the worktree. Remove ignored scratch files or explicitly unignore intended additions. Check for conflicts, excluded transforms or concurrent edits, then retry.",
                        );
                    };
                    if !git::has_agents(&diff_path, &diff.tree_oid).unwrap_or(false) {
                        return Err(
                            "A regular, tracked-or-addable AGENTS.md is required at the onboarding worktree root. Create it with the agreed project instructions.",
                        );
                    }
                    let Ok(scripts) = git::scripts(&diff_path, &diff.tree_oid) else {
                        return Err(
                            "A valid .agents/sakti.json is required in the onboarding worktree. Create or fix it with the agreed scripts, or use {\"scripts\":[]} if the user chose no scripts. The file must be regular and tracked or addable.",
                        );
                    };
                    Ok((diff, scripts))
                })
                .await
                .map_err(|_| "Onboarding check interrupted".to_owned())?;
                let (diff, scripts) = match inspected {
                    Ok(values) => values,
                    Err(reason) => return Ok(reject_review(reason)),
                };
                let Some(names) = a
                    .workflow_skills
                    .or_else(|| self.draft_workflow_skills.clone())
                else {
                    return Ok(reject_review(
                        "Include the agreed workflow_skills in Captain, Specify, Build, Verify order. Use [[],[],[],[]] if the user chose no required skills.",
                    ));
                };
                let workflow =
                    match workflow_skills::select(&mut c, &self.policy.host_data_dir, &names).await
                    {
                        Ok(workflow) => serde_json::to_value(workflow)
                            .map_err(|_| "Cannot serialize workflow")?,
                        Err(reason) => return Ok(reject_review(&reason)),
                    };
                if !diff.has_changes && !a.allow_no_changes {
                    return Ok(reject_review(
                        "No Git changes. Only pass allow_no_changes for an explicit user choice to keep the existing setup.",
                    ));
                }
                if a.validate_only {
                    return Ok(json!({
                        "ready": false, "status": "validated", "changed_files": diff.changed_files,
                        "reason": "The draft passed validation. No review was staged. Submit the user-approved draft without validate_only to stage the review."
                    }));
                }
                let result = json!({"ready": true, "status": "staged", "changed_files": diff.changed_files });
                (
                    Decision::Ready(Box::new(ReadyPayload {
                        summary: a.summary,
                        captain_handoff: a.captain_handoff,
                        workflow_skills: Some(names),
                        workflow: Some(workflow),
                        allow_no_changes: a.allow_no_changes,
                        diff,
                        scripts,
                    })),
                    result,
                )
            }
            _ => return Err("Unknown onboarding binding".into()),
        };
        if *cancel.borrow() {
            return Err("Onboarding turn stopped".into());
        }
        Ok(if self.decision.set(decision).is_ok() {
            result
        } else if let Some(existing) = self.decision.get().filter(|_| reviewing) {
            review_already_decided(existing)
        } else {
            reject("Another transition already won this turn.")
        })
    }
}

impl DomainDispatcher for OnboardingDispatcher {
    fn approval_context(&self) -> Option<Arc<ApprovalContext>> {
        Some(Arc::new(ApprovalContext {
            broker: ApprovalBroker::open(self.policy.host_data_dir.clone()),
            mission_id: self.mission.clone(),
            initial_mode: self.permission_mode,
            can_switch_mode: false,
            slot_releaser: None,
            mode_switcher: None,
        }))
    }
    fn command_guard<'a>(&'a self, stop: watch::Receiver<bool>) -> WriteLeaseFuture<'a> {
        Box::pin(async move {
            if *stop.borrow() {
                return Err("Onboarding turn stopped".into());
            }
            Ok(Box::new(()) as Box<dyn Send>)
        })
    }
    fn names(&self, role: CodemodeRole) -> Vec<String> {
        if role == ROLE {
            NAMES.iter().map(|n| (*n).into()).collect()
        } else {
            vec![]
        }
    }
    fn docs(&self, role: CodemodeRole) -> Vec<ToolDoc> {
        if role == ROLE {
            onboarding_tool_docs()
        } else {
            vec![]
        }
    }
    fn dispatch<'a>(
        &'a self,
        role: CodemodeRole,
        name: &'a str,
        args: Value,
        cancel: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            if role != ROLE || *cancel.borrow() {
                return Err("Onboarding grant unavailable".into());
            }
            if name == "skill.read" {
                return crate::harnesses::toolkits::codemode_skill(
                    self.policy.host_data_dir.clone(),
                    args,
                )
                .await;
            }
            if name == "skill.list" {
                return crate::harnesses::toolkits::codemode_skill_list(
                    self.policy.host_data_dir.clone(),
                    args,
                )
                .await;
            }
            if name == "provider.list" {
                return crate::agents::subagent_selection::list(&self.host.root(), args).await;
            }
            if name == "subagent.run" {
                if args["preset"] != "explore" {
                    return Err("Onboarding only permits explore".into());
                }
                return run_codemode_subagent(
                    &self.host,
                    &self.supervisor,
                    Scope::Onboarding,
                    &self.turn,
                    self.selection.clone(),
                    &self.policy,
                    args,
                    cancel,
                )
                .await;
            }
            let receipt = self.next(name, args, &cancel).await?;
            if name == "onboarding.ready"
                && let Ok(mut rejection) = self.review_rejection.lock()
            {
                *rejection = receipt["reason"]
                    .as_str()
                    .filter(|_| receipt["status"] == "rejected")
                    .map(str::to_owned);
            }
            Ok(receipt)
        })
    }
}

pub(super) fn onboarding_tool_docs() -> Vec<ToolDoc> {
    let string = json!({"type": "string" });
    let strings = json!({"type": "array", "items": string });
    let docs = [
        (
            "skill.read",
            "skill",
            tool_prompts::onboarding::SKILL_READ,
            json!({"name": string, "path": string }),
            vec!["name"],
        ),
        (
            "skill.list",
            "skill",
            tool_prompts::onboarding::SKILL_LIST,
            json!({"offset": {"type": "integer", "minimum": 0} }),
            vec![],
        ),
        (
            "subagent.run",
            "subagent",
            tool_prompts::onboarding::SUBAGENT_RUN,
            json!({"preset": {"enum": ["explore"] }, "task": string, "paths": strings, "title": string, "handoff": string, "provider": string, "model": string }),
            vec!["preset", "task"],
        ),
        (
            "onboarding.main_status",
            "onboarding",
            tool_prompts::onboarding::ONBOARDING_MAIN_STATUS,
            json!({}),
            vec![],
        ),
        (
            "onboarding.commit_existing_changes",
            "onboarding",
            tool_prompts::onboarding::ONBOARDING_COMMIT_EXISTING_CHANGES,
            json!({"message": string }),
            vec!["message"],
        ),
        (
            "onboarding.ready",
            "onboarding",
            tool_prompts::onboarding::ONBOARDING_READY,
            json!({"summary": string, "captain_handoff": string, "workflow_skills": {"type": "array", "items": {"type": "array", "items": string, "maxItems": 4}, "minItems": 4, "maxItems": 4 }, "allow_no_changes": {"type": "boolean" }, "validate_only": {"type": "boolean"} }),
            vec!["summary", "captain_handoff"],
        ),
    ];
    docs.into_iter().map(|(n, ns, copy, props, req)| {
        let output_schema = if n == "onboarding.ready" {
            json!({"type": "object", "required": ["ready", "status"], "properties": {
                "ready": {"type":"boolean"},
                "status": {"enum":["validated", "staged", "rejected", "already_staged"]},
                "changed_files": strings, "code": string, "reason": string,
            }})
        } else {
            json!({"type": "object"})
        };
        ToolDoc { name: n.into(), namespace: Some(ns.into()), summary: copy.summary.into(), guidelines: vec![copy.usage.into()], examples: vec![copy.example.into()],
        input_schema: json!({"type": "object", "properties": props, "required": req, "additionalProperties": false }), output_schema, mcp_annotations: None, is_mcp: false, inline_eligible: false, omit_project_for_single_project: true } }).chain(std::iter::once(provider_list_doc())).collect()
}
