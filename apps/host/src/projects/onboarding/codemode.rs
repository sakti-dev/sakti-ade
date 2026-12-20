//! Only these four workflow bindings supplement the shared workspace catalog.
//! The agent can propose a dirty commit; it cannot grant confirmation.
use super::{PendingDirtyCommit, ReadyPayload, git};
use crate::{
    db::{self, activity::Scope},
    harnesses::{
        Harnesses,
        toolkits::{
            codemode::{
                approvals::{ApprovalBroker, ApprovalContext},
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
use rusqlite::Connection;
use sakti_protocol::{AgentSelection, ToolActivity, ToolStatus};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::watch;
use uuid::Uuid;

pub(super) const ROLE: CodemodeRole = CodemodeRole::ProjectOnboarding;
const NAMES: [&str; 5] = [
    "skill.read",
    "skill.list",
    "subagent.run",
    "onboarding.commit_existing_changes",
    "onboarding.ready",
];

#[derive(Clone, Debug)]
pub(super) enum Decision {
    Ready(Box<ReadyPayload>),
    Dirty(PendingDirtyCommit),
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
    pub base: String,
    pub branch: String,
    pub decision: Arc<OnceLock<Decision>>,
    pub inspected_repo: Arc<AtomicBool>,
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
fn prior_inspection(
    c: &Connection,
    mission: &str,
    project: &str,
    project_name: &str,
) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM conversation_tool_calls t JOIN codemode_runs r
        ON r.script_id=t.parent_script_id AND r.scope=t.scope AND r.turn_id=t.turn_id
        WHERE t.scope='onboarding' AND r.conversation_id=?1 AND t.project IN (?2,?3) AND t.failed=0
        AND (t.path IS NULL OR substr(t.path,1,1)!='/')
        AND (t.name IN ('read','ls','find','grep') OR t.name GLOB 'git.*' OR t.name GLOB 'git_*' OR t.name GLOB 'codedb.*' OR t.name GLOB 'codedb_*'))",
        (mission, project, project_name), |r| r.get(0))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadyArgs {
    summary: String,
    captain_handoff: String,
    workflow_skills: Option<[Vec<String>; 4]>,
    #[serde(default)]
    allow_no_changes: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirtyArgs {
    message: String,
}

fn reject(reason: &str) -> Value {
    json!({"code": "precondition_failed", "reason": reason })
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
    fn db(&self) -> Result<Connection, String> {
        db::open(
            self.policy.host_data_dir.join("host.sqlite3"),
            db::Policy::Observation,
        )
        .map_err(|_| "Onboarding store unavailable".into())
    }
    fn next(
        &self,
        name: &str,
        args: Value,
        cancel: &watch::Receiver<bool>,
    ) -> Result<Value, String> {
        if *cancel.borrow() {
            return Err("Onboarding turn stopped".into());
        }
        let c = self.db()?;
        if self.decision.get().is_some() {
            return Ok(reject(
                "A transition or dirty-commit proposal was already recorded this turn.",
            ));
        }
        let mount = &self.policy.projects[0];
        let path = &mount.worktree_root;
        let main = crate::projects::git::checkout(&self.repo.root)
            .map_err(|_| "Main checkout unavailable")?;
        if main.root != self.repo.root
            || main.common_dir != self.repo.common_dir
            || !git::identify(&main, path).is_ok_and(|t| t.commit == self.base)
        {
            return Ok(reject("The pinned onboarding worktree changed."));
        }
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
                if main.commit != self.base
                    || !git::branch(&main).is_ok_and(|b| b == self.branch)
                    || !git::pristine(path).unwrap_or(false)
                {
                    return Ok(reject(
                        "Main must still match the base and the draft must be clean before proposing a dirty commit.",
                    ));
                }
                let notice =
                    git::changes(&main).map_err(|_| "Cannot inspect main checkout changes")?;
                if !notice.can_commit || notice.entries.is_empty() {
                    return Ok(reject("There are no safely committable existing changes."));
                }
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
                    return Ok(reject(
                        "Expected summary, captain_handoff, optional four skill lists and optional allow_no_changes.",
                    ));
                };
                if a.summary.trim().is_empty() || a.summary.len() > 8192 {
                    return Ok(reject("Provide a nonempty summary of at most 8192 bytes."));
                }
                if a.captain_handoff.trim().is_empty()
                    || a.captain_handoff.contains('\0')
                    || a.captain_handoff.len() > 16_384
                {
                    return Ok(reject(
                        "captain_handoff must be nonempty and at most 16384 UTF-8 bytes.",
                    ));
                }
                if !self.inspected_repo.load(Ordering::Acquire)
                    && !prior_inspection(&c, &self.mission, &mount.project_id, &mount.name)
                        .map_err(|_| "Cannot verify inspection history")?
                {
                    return Ok(reject(
                        "Inspect this repository with a workspace read, search, Git or CodeDB call first.",
                    ));
                }
                let Ok(diff) = git::worktree_diff(path, &self.base) else {
                    return Ok(reject(
                        "Cannot freeze a complete review of the worktree. Remove ignored scratch files or explicitly unignore intended additions. Check for conflicts, excluded transforms or concurrent edits, then retry.",
                    ));
                };
                let Ok(scripts) = git::scripts(path, &diff.tree_oid) else {
                    return Ok(reject(
                        ".agents/sakti.json must be a regular, tracked-or-addable valid Sakti Settings document. Fix it or remove it.",
                    ));
                };
                let names = a
                    .workflow_skills
                    .or_else(|| self.draft_workflow_skills.clone());
                let workflow = match &names {
                    None => None,
                    Some(names) => {
                        match workflow_skills::select(&c, &self.policy.host_data_dir, names) {
                            None => {
                                return Ok(reject(
                                    "Choose installed, enabled workflow skills for Captain, Specify, Build and Verify.",
                                ));
                            }
                            Some(w) => Some(
                                serde_json::to_value(w).map_err(|_| "Cannot serialize workflow")?,
                            ),
                        }
                    }
                };
                if !diff.has_changes && !a.allow_no_changes {
                    return Ok(reject(
                        "No Git changes. Only pass allow_no_changes for an explicit user choice to keep the existing setup.",
                    ));
                }
                let result = json!({"ready": true, "changed_files": diff.changed_files });
                (
                    Decision::Ready(Box::new(ReadyPayload {
                        summary: a.summary,
                        captain_handoff: a.captain_handoff,
                        workflow_skills: names,
                        workflow,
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
            let this = self.clone();
            let name = name.to_owned();
            tokio::task::spawn_blocking(move || this.next(&name, args, &cancel))
                .await
                .map_err(|_| "Onboarding check interrupted".to_owned())?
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
            "Read an enabled skill's SKILL.md or a supporting relative file.",
            json!({"name": string, "path": string }),
            vec!["name"],
            "Use the exact enabled skill name; omit path to read SKILL.md.",
            "await skill.read({name:'tdd'})",
        ),
        (
            "skill.list",
            "skill",
            "List enabled skills with their descriptions.",
            json!({"offset": {"type": "integer", "minimum": 0} }),
            vec![],
            "Optional offset paginates when more than 24 skills are enabled.",
            "await skill.list({})",
        ),
        (
            "subagent.run",
            "subagent",
            "Delegate read-only repository exploration.",
            json!({"preset": {"enum": ["explore"] }, "task": string, "paths": strings, "title": string, "handoff": string }),
            vec!["preset", "task"],
            "Only explore is granted.",
            "await subagent.run({preset:'explore',task:'Identify documented test commands'})",
        ),
        (
            "onboarding.commit_existing_changes",
            "onboarding",
            "Propose a separate main-checkout commit.",
            json!({"message": string }),
            vec!["message"],
            "Explicit human confirmation is required. Never claim a pending proposal was committed.",
            "await onboarding.commit_existing_changes({message:'Document the local development setup'})",
        ),
        (
            "onboarding.ready",
            "onboarding",
            "Freeze one review of the isolated draft.",
            json!({"summary": string, "captain_handoff": string, "workflow_skills": {"type": "array", "items": strings, "minItems": 4, "maxItems": 4 }, "allow_no_changes": {"type": "boolean" } }),
            vec!["summary", "captain_handoff"],
            "Inspect the repo first; fix any precondition_failed and retry within this script. Only Complete integrates.",
            "await onboarding.ready({summary:'Set up workflows',captain_handoff:'Run the smoke task before release.'})",
        ),
    ];
    docs.into_iter().map(|(n, ns, s, props, req, g, e)|ToolDoc { name: n.into(), namespace: Some(ns.into()), summary: s.into(), guidelines: vec![g.into()], examples: vec![e.into()],
        input_schema: json!({"type": "object", "properties": props, "required": req, "additionalProperties": false }), output_schema: json!({"type": "object" }), mcp_annotations: None, is_mcp: false, inline_eligible: false, omit_project_for_single_project: true }).collect()
}
