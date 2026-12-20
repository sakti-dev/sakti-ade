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
                port::{CodemodePortConfig, codemode_port},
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
        // Status, branches and diff are synthetic for a single-OID grant; they
        // cannot turn an otherwise unexamined review into a pass.
        if t.status == ToolStatus::Completed
            && t.parent_script_id.is_some()
            && matches!(
                t.name.as_deref(),
                Some("read" | "ls" | "grep" | "find" | "git_show" | "git_log")
            )
        {
            self.0.store(true, Ordering::Release);
        }
    }
}
pub(crate) struct VerifyDispatcher {
    root: PathBuf,
    input: ReviewInput,
    evidence: Arc<Evidence>,
    capture: Arc<OnceLock<ReviewVerdict>>,
    check: Check,
}
impl DomainDispatcher for VerifyDispatcher {
    fn names(&self, r: CodemodeRole) -> Vec<String> {
        if r == CodemodeRole::Verify {
            vec!["read_skill".into(), "submit_verdict".into()]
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
                "read_skill",
                None,
                "Read an enabled Host skill.",
                "Use its exact name.",
                "{}",
                object("name:s"),
                json!({}),
            ),
            doc(
                "submit_verdict",
                None,
                "Submit one verdict on this inspected review.",
                "Inspect the pinned commits first.",
                "{}",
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
        if a["limit"].as_u64() == Some(0)
            || (name == "git_log" && value["commits"].as_array().is_none_or(Vec::is_empty))
        {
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
        // git_show is allowed to inspect the exact commit message; a whole-tree
        // patch can include hidden files not discoverable by the file reader.
        if name == "git_show" {
            value["diff"] = json!("");
        }
        if !review::evidence_safe(&value.to_string()) {
            return Err("Unsafe review evidence".into());
        }
        if name.starts_with("codedb_") {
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
            if n == "read_skill" {
                return toolkits::codemode_skill(self.root.clone(), a).await;
            }
            if n != "submit_verdict" {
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

pub(super) async fn build_verify_codemode_port(
    host: &Harnesses,
    service: &Service,
    s: &Snapshot,
    input: ReviewInput,
    selection: AgentSelection,
    stop: watch::Receiver<bool>,
    receipt: snapshot_read::VerdictCapture,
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
    let port = codemode_port(host, &run, selection, cfg);
    Ok(Arc::new(move |req, tx, stop| {
        let (port, submitted, receipt, check) = (
            port.clone(),
            submitted.clone(),
            receipt.clone(),
            check.clone(),
        );
        Box::pin(async move {
            let result = port(req, tx, stop).await?;
            if check().await
                && let Some(value) = submitted.get()
            {
                let _ = receipt.set(json!(value));
            }
            Ok(result)
        })
    }))
}
