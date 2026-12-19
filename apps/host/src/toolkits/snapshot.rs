//! One direct, attempt-bound identity. No discovery or proxy on the MCP side;
//! no dependencies on the Verify service in standalone harness mounts.
use super::{Grant, Harnesses, Role, Submission, Submitted, bind, bounded, exact};
use rusqlite::{Connection, params};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunPort;
use serde_json::{Value, json};
use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// Structurally identical to mission_verify::SnapshotRead; Services checks the
// two boundaries together. The reader alone resolves Project and commit pins.
pub(crate) type SnapshotRead = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<String, &'static str>> + Send>>
        + Send
        + Sync,
>;

#[allow(
    dead_code,
    reason = "Standalone snapshot tests exercise a read-only grant"
)]
pub(crate) fn verify_snapshot(
    host: &Harnesses,
    attempt_id: &str,
    selection: &AgentSelection,
    read: SnapshotRead,
) -> RunPort {
    bind_snapshot(host, attempt_id, selection, read, None)
}

pub(crate) fn verify_submission(
    host: &Harnesses,
    attempt_id: &str,
    selection: &AgentSelection,
    read: SnapshotRead,
    receipt: Submitted,
) -> RunPort {
    let submission = Submission {
        name: super::VERDICT,
        description: "Submit the verdict on the exact pinned review candidate. Use findings when acceptance evidence is missing.",
        schema: super::schema::review_verdict(),
        validate: Arc::new(|args| {
            super::typed::<crate::lifecycle_contract::ReviewVerdict>(args).is_some()
        }),
        result: receipt,
        human_approval: false,
    };
    bind_snapshot(host, attempt_id, selection, read, Some(submission))
}

fn bind_snapshot(
    host: &Harnesses,
    attempt_id: &str,
    selection: &AgentSelection,
    read: SnapshotRead,
    verdict: Option<Submission>,
) -> RunPort {
    bind(
        host,
        attempt_id,
        selection.clone(),
        Role::Verify(Access {
            read,
            verdict,
            rejected: AtomicBool::new(false),
        }),
    )
}

pub(super) struct Access {
    read: SnapshotRead,
    pub(super) verdict: Option<Submission>,
    rejected: AtomicBool,
}

impl Grant {
    pub(in super::super) fn is_snapshot(&self) -> bool {
        matches!(self.role, Role::Verify(_))
    }

    pub(super) fn reject_snapshot_read(&self) {
        if let Role::Verify(access) = &self.role {
            access.rejected.store(true, Ordering::Release);
        }
    }

    pub(in super::super) fn snapshot_rejected(&self) -> bool {
        matches!(&self.role, Role::Verify(access) if access.rejected.load(Ordering::Acquire))
    }
}

pub(super) fn current(db: &Connection, run: &str, selection: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM verify_runs r
         JOIN verify_reviewer_bindings k USING(run_id)
         JOIN lifecycle_reviews v USING(review_id)
         JOIN lifecycle_state s USING(review_id,build_id,round)
         JOIN build_authorizations b USING(build_id)
         JOIN mission_delivery_gate g USING(build_id,mission_id)
         JOIN specify_approvals a USING(mission_id,revision)
         WHERE r.run_id=?1 AND k.selection_json=?2 AND r.kind='review' AND r.state='running'
           AND r.seq=(SELECT max(seq) FROM verify_runs WHERE review_id=v.review_id)
           AND v.verdict_json IS NULL AND s.phase='verify' AND s.blocker IS NULL
           AND s.resume_required=0 AND b.state='ready'
           AND b.revision=g.approved_revision AND b.revision=g.spec_revision)",
        params![run, selection],
        |row| row.get(0),
    )
}

fn arguments(args: &Value) -> Option<(&str, &str)> {
    if !exact(args, &["project_id", "path"]) {
        return None;
    }
    let project = bounded(&args["project_id"], 36)?;
    let id = uuid::Uuid::try_parse(project).ok()?;
    let path = bounded(&args["path"], 512)?;
    (id.get_version_num() == 4
        && id.get_variant() == uuid::Variant::RFC4122
        && id.to_string() == project
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | "..")))
    .then_some((project, path))
}

impl Access {
    pub(super) async fn invoke(
        &self,
        grant: &Arc<Grant>,
        available: bool,
        args: &Value,
    ) -> Option<Value> {
        let denied = || {
            grant.reject_snapshot_read();
            None
        };
        let Some((project, path)) = arguments(args) else {
            return denied();
        };
        if !available || !grant.active().await {
            return denied();
        }
        let result = (self.read)(project.to_owned(), path.to_owned()).await;
        if !grant.active().await {
            return denied();
        }
        // The callback returns labeled text or a closed, non-sensitive code.
        // Do not expose an arbitrary error string, clip bytes or turn an error
        // into apparently successful evidence.
        match result {
            Ok(text) if !text.is_empty() && text.len() <= 64 * 1024 => Some(json!({"text":text})),
            Err(code)
                if !code.is_empty()
                    && code.len() <= 64
                    && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') =>
            {
                Some(json!({"error":code}))
            }
            _ => {
                grant.reject_snapshot_read();
                Some(json!({"error":"review_file_unavailable"}))
            }
        }
    }
}
