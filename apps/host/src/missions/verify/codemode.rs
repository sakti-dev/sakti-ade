//! Fresh reviewer. Mounts are the FD-backed object stores of the inspected
//! review, not live Project paths supplied by the provider.
use super::{Service, git::ReviewObjects, review, snapshot_read, store::Snapshot};
use crate::{
    db::activity::Scope,
    harnesses::{
        Harnesses,
        toolkits::{
            self,
            codemode::{
                catalog::{doc, object},
                declarations::ToolDoc,
                port::{CodemodePortConfig, codemode_port_with_session},
                roles::CodemodeRole,
                supervisor::{DomainDispatcher, Supervisor, SupervisorEvents},
            },
            workspace::paths::{PathPolicy, ProjectMount},
        },
    },
    lifecycle_contract::{ReviewInput, ReviewVerdict},
};
use sakti_protocol::{AgentSelection, ToolActivity, ToolStatus};
use sakti_runtime_contract::RunPort;
use serde_json::{Value, json};
use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::sync::watch;

type Check = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;
#[derive(Default)]
struct Evidence(AtomicBool, AtomicUsize);
impl SupervisorEvents for Evidence {
    fn on_tool_finished(&self, t: ToolActivity) {
        if t.status == ToolStatus::Completed
            && t.parent_script_id.is_some()
            && matches!(
                t.name.as_deref(),
                Some(
                    "read"
                        | "ls"
                        | "grep"
                        | "find"
                        | "verify.commit"
                        | "verify.diff"
                        | "codedb.context"
                        | "codedb.explain"
                        | "codedb.callpath"
                        | "codedb.symbol"
                        | "codedb.callers"
                        | "codedb.outline"
                )
            )
        {
            self.0.store(true, Ordering::Release);
        }
    }
}
pub(crate) struct VerifyDispatcher {
    root: PathBuf,
    input: ReviewInput,
    mounts: Vec<ProjectMount>,
    evidence: Arc<Evidence>,
    capture: Arc<OnceLock<ReviewVerdict>>,
    check: Check,
}
impl VerifyDispatcher {
    fn select_pin(
        &self,
        selector: Option<&str>,
    ) -> Result<(&crate::lifecycle_contract::ReviewedProject, &ProjectMount), String> {
        let idx = match selector {
            None if self.input.projects.len() == 1 => 0,
            None => return Err("Multiple projects in review; pass project".into()),
            Some(sel) => self
                .input
                .projects
                .iter()
                .position(|p| p.project_id == sel)
                .or_else(|| {
                    self.mounts
                        .iter()
                        .position(|m| m.project_id == sel || m.name == sel)
                })
                .ok_or_else(|| "Unknown project in pinned review".to_owned())?,
        };
        let pin = self
            .input
            .projects
            .get(idx)
            .ok_or("Missing pinned project")?;
        let mount = self
            .mounts
            .iter()
            .find(|m| m.project_id == pin.project_id)
            .ok_or("Missing pinned mount")?;
        Ok((pin, mount))
    }

    fn charge_evidence(&self, bytes: usize) -> Result<(), String> {
        self.evidence
            .1
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes)
                    .filter(|&total| total <= snapshot_read::TOTAL)
            })
            .map(|_| ())
            .map_err(|_| "Review evidence budget exhausted".into())
    }

    fn git_pinned(
        &self,
        repo_root: &std::path::Path,
        args: &[&str],
        limit: usize,
    ) -> Result<String, String> {
        let mut cmd = crate::projects::git::command().map_err(|_| "Git unavailable")?;
        cmd.current_dir(repo_root)
            .args([
                "--literal-pathspecs",
                "-c",
                "core.quotePath=false",
                "-c",
                "diff.renames=false",
                "-c",
                "log.showSignature=false",
            ])
            .args(args);
        let bytes = crate::projects::git::run(
            &mut cmd,
            &[],
            limit,
            false,
            std::time::Instant::now() + std::time::Duration::from_secs(12),
        )
        .map_err(|_| "Pinned Git inspection failed or exceeded budget")?;
        String::from_utf8(bytes).map_err(|_| "Non-UTF-8 pinned Git metadata".into())
    }

    fn inspect_commit(&self, a: &Value) -> Result<Value, String> {
        let (pin, mount) = self.select_pin(a["project"].as_str())?;
        let raw = self.git_pinned(
            &mount.worktree_root,
            &[
                "show",
                "--no-patch",
                "--format=%H%x1f%h%x1f%an%x1f%aI%x1f%s%x1f%b",
                &pin.mission_commit,
            ],
            64 * 1024,
        )?;
        let mut parts = raw.splitn(6, '\x1f');
        let oid = parts.next().unwrap_or("").trim();
        let short_oid = parts.next().unwrap_or("").trim();
        let author = parts.next().unwrap_or("").trim();
        let date = parts.next().unwrap_or("").trim();
        let subject = parts.next().unwrap_or("").trim();
        let body = parts.next().unwrap_or("").trim();
        let base_range = format!("{}..{}", pin.target_commit, pin.mission_commit);
        let changed_raw = self
            .git_pinned(
                &mount.worktree_root,
                &[
                    "diff-tree",
                    "--no-commit-id",
                    "--name-only",
                    "-r",
                    &base_range,
                ],
                64 * 1024,
            )
            .or_else(|_| {
                self.git_pinned(
                    &mount.worktree_root,
                    &[
                        "diff-tree",
                        "--no-commit-id",
                        "--name-only",
                        "-r",
                        "--root",
                        &pin.mission_commit,
                    ],
                    64 * 1024,
                )
            })
            .unwrap_or_default();
        let changed_files: Vec<String> = changed_raw
            .lines()
            .map(str::trim)
            .filter(|p| !p.is_empty() && snapshot_read::allowed(p))
            .take(500)
            .map(str::to_owned)
            .collect();
        let value = json!({
            "project_id": pin.project_id,
            "oid": oid,
            "short_oid": short_oid,
            "author": author,
            "date": date,
            "subject": subject,
            "body": body,
            "changed_files": changed_files,
        });
        let encoded = value.to_string();
        if !review::evidence_safe(&encoded) {
            return Err("Unsafe review evidence".into());
        }
        self.charge_evidence(encoded.len())?;
        Ok(value)
    }

    fn inspect_diff(&self, a: &Value) -> Result<Value, String> {
        let (pin, mount) = self.select_pin(a["project"].as_str())?;
        let requested_path = a["path"].as_str().map(|p| p.trim_start_matches("./"));
        if let Some(p) = requested_path
            && (!snapshot_read::allowed(p) || p.starts_with('-') || p.contains(".."))
        {
            return Err("Path denied by review policy".into());
        }
        let changed_raw = self
            .git_pinned(
                &mount.worktree_root,
                &[
                    "diff",
                    "--name-only",
                    &pin.target_commit,
                    &pin.mission_commit,
                    "--",
                ],
                64 * 1024,
            )
            .unwrap_or_default();
        let allowed_paths: Vec<String> = match requested_path {
            Some(p) => vec![p.to_owned()],
            None => changed_raw
                .lines()
                .map(str::trim)
                .filter(|p| !p.is_empty() && snapshot_read::allowed(p))
                .take(200)
                .map(str::to_owned)
                .collect(),
        };
        let diff = if allowed_paths.is_empty() {
            String::new()
        } else {
            let mut args: Vec<&str> = vec![
                "diff",
                "--no-ext-diff",
                &pin.target_commit,
                &pin.mission_commit,
                "--",
            ];
            for p in &allowed_paths {
                args.push(p.as_str());
            }
            self.git_pinned(&mount.worktree_root, &args, 128 * 1024)?
        };
        const MAX_DIFF_BYTES: usize = 64 * 1024;
        let truncated = diff.len() > MAX_DIFF_BYTES;
        let bounded = if truncated {
            diff[..diff.floor_char_boundary(MAX_DIFF_BYTES)].to_owned()
        } else {
            diff
        };
        if !review::evidence_safe(&bounded) {
            return Err("Unsafe review evidence".into());
        }
        self.charge_evidence(bounded.len())?;
        Ok(json!({
            "project_id": pin.project_id,
            "base_commit": pin.target_commit,
            "head_commit": pin.mission_commit,
            "paths": allowed_paths,
            "diff": bounded,
            "truncated": truncated,
        }))
    }
}
impl DomainDispatcher for VerifyDispatcher {
    fn names(&self, r: CodemodeRole) -> Vec<String> {
        if r == CodemodeRole::Verify {
            vec![
                "skill.read".into(),
                "skill.list".into(),
                "verify.commit".into(),
                "verify.diff".into(),
                "verify.submit_verdict".into(),
            ]
        } else {
            vec![]
        }
    }
    fn docs(&self, r: CodemodeRole) -> Vec<ToolDoc> {
        if r != CodemodeRole::Verify {
            return vec![];
        }
        vec![
            doc(
                "skill.read",
                Some("skill"),
                "Read an enabled Host skill's SKILL.md or a supporting relative file.",
                "Use its exact name; omit path to read SKILL.md.",
                "{name:'code-review'}",
                object("name:s path?:s"),
                json!({}),
            ),
            doc(
                "skill.list",
                Some("skill"),
                "List enabled Host skills with their descriptions.",
                "Optional offset paginates when more than 24 skills are enabled.",
                "{}",
                object("offset?:n"),
                json!({}),
            ),
            doc(
                "verify.commit",
                Some("verify"),
                "Inspect the pinned review commit metadata and allowed changed file list.",
                "Pass project when reviewing multiple projects.",
                "{}",
                object("project?:s"),
                object(
                    "project_id:s oid:s short_oid:s author:s date:s subject:s body:s changed_files:s[]",
                ),
            ),
            doc(
                "verify.diff",
                Some("verify"),
                "Inspect the bounded policy-filtered diff between the pinned target and mission commits.",
                "Optional path restricts the diff to one allowed file.",
                "{}",
                object("project?:s path?:s"),
                object("project_id:s base_commit:s head_commit:s paths:s[] diff:s truncated:b"),
            ),
            doc(
                "verify.submit_verdict",
                Some("verify"),
                "Submit one verdict on this inspected review.",
                "Inspect the pinned commits first.",
                "{verdict:'passed',summary:'Verified changes.'}",
                toolkits::verdict_schema(),
                json!({}),
            ),
        ]
    }
    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        (self.check)()
    }
    fn filter_core(&self, name: &str, a: &Value, mut value: Value) -> Result<Value, String> {
        // Keep the existing safe-evidence rules when expanding from one file
        // reader to search/list. Filter before any result reaches the helper.
        // A zero-page log is a successful synthetic reply from the core, not
        // an object inspection. Never record it as a completed evidence call.
        if a["limit"].as_u64() == Some(0) {
            return Err("No pinned evidence was requested or returned".into());
        }
        let rel = a["path"].as_str().unwrap_or(".");
        let allowed = |p: &str| snapshot_read::allowed(p.trim_start_matches("./"));
        if rel != "." && !allowed(rel) {
            return Err("Path denied by review policy".into());
        }
        if let Some(rows) = value.get_mut("entries").and_then(Value::as_array_mut) {
            rows.retain(|e| {
                e["name"]
                    .as_str()
                    .is_some_and(|n| allowed(&format!("{rel}/{n}")))
            });
        }
        if let Some(rows) = value.get_mut("files").and_then(Value::as_array_mut) {
            rows.retain(|e| e.as_str().is_some_and(|n| allowed(&format!("{rel}/{n}"))));
        }
        if let Some(rows) = value.get_mut("matches").and_then(Value::as_array_mut) {
            rows.retain(|e| {
                e["path"]
                    .as_str()
                    .is_some_and(|n| allowed(&format!("{rel}/{n}")))
                    && review::evidence_safe(&e.to_string())
            });
            let count = rows.len();
            value["total_shown"] = json!(count);
        }
        if !review::evidence_safe(&value.to_string()) {
            return Err("Unsafe review evidence".into());
        }
        if name.starts_with("codedb.") {
            let bytes = value["text"]
                .as_str()
                .ok_or("Missing indexed evidence")?
                .len();
            self.evidence
                .1
                .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                    used.checked_add(bytes)
                        .filter(|&total| total <= snapshot_read::TOTAL)
                })
                .map_err(|_| "Review index evidence budget exhausted")?;
        }
        Ok(value)
    }
    fn dispatch<'a>(
        &'a self,
        r: CodemodeRole,
        n: &'a str,
        a: Value,
        stop: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async move {
            if r != CodemodeRole::Verify || *stop.borrow() || !(self.check)().await {
                return Err("Review revoked".into());
            }
            if n == "skill.read" {
                return toolkits::codemode_skill(self.root.clone(), a).await;
            }
            if n == "skill.list" {
                return toolkits::codemode_skill_list(self.root.clone(), a).await;
            }
            if n == "verify.commit" {
                return self.inspect_commit(&a);
            }
            if n == "verify.diff" {
                return self.inspect_diff(&a);
            }
            if n != "verify.submit_verdict" {
                return Err("Unknown Verify binding".into());
            }
            let bad = |reason: &str| Ok(json!({"code":"precondition_failed","reason":reason}));
            if !self.evidence.0.load(Ordering::Acquire) {
                return bad("Inspect a pinned Project first");
            }
            let Some(verdict) = review::parse::<ReviewVerdict>(&a.to_string()) else {
                return bad("Invalid verdict schema");
            };
            if !review::valid(&verdict, &self.input) {
                return bad("Invalid or out-of-scope findings");
            }
            if *stop.borrow() || stop.has_changed().is_err() {
                return Err("Review stopped".into());
            }
            if self.capture.set(verdict).is_err() {
                return bad("Verdict already submitted");
            }
            Ok(json!({"submitted":true}))
        })
    }
}
pub(crate) fn config(
    host: &Harnesses,
    supervisor: Supervisor,
    run: &str,
    input: ReviewInput,
    mounts: Vec<ProjectMount>,
    check: Check,
) -> Result<(CodemodePortConfig, Arc<OnceLock<ReviewVerdict>>), String> {
    if input.projects.is_empty()
        || input.projects.len() != mounts.len()
        || input.projects.iter().any(|p| {
            !crate::builds::git::oid(&p.mission_commit)
                || mounts
                    .iter()
                    .filter(|m| {
                        m.project_id == p.project_id
                            && m.pinned_commit.as_ref() == Some(&p.mission_commit)
                    })
                    .count()
                    != 1
        })
    {
        return Err("Incomplete review pins".into());
    }
    let evidence = Arc::new(Evidence::default());
    let capture = Arc::new(OnceLock::new());
    let root = host.root();
    let conversation = input.review_id.clone();
    let domain = VerifyDispatcher {
        root: root.clone(),
        input,
        mounts: mounts.clone(),
        evidence: evidence.clone(),
        capture: capture.clone(),
        check,
    };
    let policy = Arc::new(PathPolicy {
        role: CodemodeRole::Verify,
        host_data_dir: root,
        home_dir: None,
        projects: mounts,
        other_registered_project_roots: vec![],
        allowed_external_roots: Some(vec![]),
    });
    Ok((
        CodemodePortConfig {
            scope: Scope::Verify,
            turn_id: run.into(),
            conversation_id: conversation,
            supervisor,
            events: evidence,
            domain: Some(Arc::new(domain)),
            policy,
            registry: Arc::default(),
            index: None,
        },
        capture,
    ))
}

#[allow(
    clippy::too_many_arguments,
    reason = "Preserve independently frozen review inputs and stop lease"
)]
pub(super) async fn build_verify_codemode_port(
    host: &Harnesses,
    service: &Service,
    s: &Snapshot,
    input: ReviewInput,
    selection: AgentSelection,
    stop: watch::Receiver<bool>,
    receipt: snapshot_read::VerdictCapture,
    context: String,
    check_receipt: Option<super::check::Receipt>,
) -> Result<RunPort, String> {
    let run = &s.run.as_ref().ok_or("Missing review")?.id;
    let ledger = s.ledger.as_ref().ok_or("Missing ledger")?;
    let mut objects = Vec::new();
    let mut mounts = Vec::new();
    for pin in &input.projects {
        let member = ledger
            .members
            .iter()
            .find(|m| m.id == pin.project_id)
            .ok_or("Missing member")?;
        let source = ReviewObjects::open(member, pin, &stop).await?;
        mounts.push(ProjectMount {
            project_id: member.id.clone(),
            name: member.id.clone(),
            worktree_root: source.dir.clone(),
            pinned_commit: Some(pin.mission_commit.clone()),
        });
        objects.push(source);
    }
    let objects = Arc::new(objects);
    host.warm_indexes(&mounts);
    let service = service.clone();
    let s = s.clone();
    let run = run.clone();
    let owner = service.clone();
    let snapshot = s.clone();
    let check: Check = Arc::new(move || {
        let (host, scope, stores, stop) =
            (service.clone(), s.clone(), objects.clone(), stop.clone());
        Box::pin(async move {
            if *stop.borrow()
                || stop.has_changed().is_err()
                || !host
                    .snapshot(&scope.mission)
                    .await
                    .is_ok_and(|v| v.as_ref() == Some(&scope))
            {
                return false;
            }
            for source in stores.iter() {
                if source.confirm(&stop).await.is_err() {
                    return false;
                }
            }
            true
        })
    });
    let (cfg, submitted) = config(
        host,
        Supervisor::new(&host.root())?,
        &run,
        input,
        mounts,
        check.clone(),
    )?;
    // A new physical operation owns a single fresh configuration. Never
    // clone consumed authority or reuse a port from a prior attempt.
    let host = host.clone();
    let cfg = std::sync::Mutex::new(Some(cfg));
    Ok(Arc::new(move |req, tx, stop| {
        let cfg = cfg.lock().ok().and_then(|mut c| c.take());
        let (
            submitted,
            receipt,
            check,
            service,
            snapshot,
            host,
            run,
            selection,
            context,
            check_receipt,
        ) = (
            submitted.clone(),
            receipt.clone(),
            check.clone(),
            owner.clone(),
            snapshot.clone(),
            host.clone(),
            run.clone(),
            selection.clone(),
            context.clone(),
            check_receipt.clone(),
        );
        Box::pin(async move {
            use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
            let reject = || RunFailure {
                code: RunErrorCode::PolicyUnsupported,
                dispatch: DispatchState::NotDispatched,
            };
            let cfg = cfg.ok_or_else(reject)?;
            if *stop.borrow()
                || !check().await
                || req.attempt_id != run
                || req.selection != selection
            {
                return Err(reject());
            }
            let session = if super::native::supported(&selection) {
                let desc = cfg.descriptor_description();
                Some(
                    super::native::prepare(&service, snapshot, &req, desc, context, check_receipt)
                        .await
                        .map_err(|_| reject())?,
                )
            } else {
                None
            };
            if *stop.borrow() || !check().await {
                return Err(reject());
            }
            let port = codemode_port_with_session(
                &host,
                &run,
                selection,
                cfg,
                session.as_ref().map(|s| s.plan.clone()),
            );
            let result = port(req, tx, stop).await;
            if let Some(session) = session {
                // Only the adapter's positive pre-offer witness or completed
                // native checkpoint is recorded; errors cannot create either.
                if session
                    .record(&service, &run, &result, submitted.get().is_some())
                    .await
                    .is_err()
                {
                    return Err(RunFailure {
                        code: RunErrorCode::Protocol,
                        dispatch: DispatchState::Dispatched,
                    });
                }
            }
            let result = result?;
            if check().await
                && let Some(value) = submitted.get()
            {
                let _ = receipt.set(json!(value));
            }
            Ok(result)
        })
    }))
}
