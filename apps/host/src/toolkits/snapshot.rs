//! One direct, attempt-bound identity. No discovery or proxy on the MCP side;
//! no dependencies on the Verify service in standalone harness mounts.
use super::Grant;
#[cfg(test)]
use super::{Harnesses, Role, Submission, bind, bounded, exact};
#[cfg(test)]
use sakti_protocol::AgentSelection;
#[cfg(test)]
use sakti_runtime_contract::RunPort;
#[cfg(test)]
use serde_json::{Value, json};
#[cfg(test)]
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
#[cfg(test)]
pub(crate) type SnapshotRead = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<String, &'static str>> + Send>>
        + Send
        + Sync,
>;

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
pub(super) struct Access {
    read: SnapshotRead,
    pub(super) verdict: Option<Submission>,
    rejected: AtomicBool,
}

impl Grant {
    pub(in super::super) fn is_snapshot(&self) -> bool {
        #[cfg(test)]
        {
            matches!(self.role, Role::Verify(_))
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    pub(super) fn reject_snapshot_read(&self) {
        #[cfg(test)]
        if let Role::Verify(access) = &self.role {
            access.rejected.store(true, Ordering::Release);
        }
    }

    pub(in super::super) fn snapshot_rejected(&self) -> bool {
        #[cfg(test)]
        {
            matches!(&self.role, Role::Verify(access) if access.rejected.load(Ordering::Acquire))
        }
        #[cfg(not(test))]
        {
            false
        }
    }
}

const CURRENT: &str = "SELECT EXISTS(SELECT 1 FROM verify_runs r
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
           AND b.revision=g.approved_revision AND b.revision=g.spec_revision)";

pub(super) async fn current_sqlx(
    db: &mut reylo::sqlx::SqliteConnection,
    run: &str,
    selection: &str,
) -> reylo::sqlx::Result<bool> {
    reylo::sqlx::query_scalar(CURRENT)
        .bind(run)
        .bind(selection)
        .fetch_one(db)
        .await
}

#[cfg(test)]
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

#[cfg(test)]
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
