//! One review attempt, no discovery or fallback. An unused optional grant is
//! harmless; a denied, cancelled or abandoned read is not evidence of success.
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

use sakti_protocol::AgentSelection;
use sakti_runtime_contract::RunPort;
use tokio::sync::watch;

use super::{Service, git, id, review, stopped, store::Snapshot};

pub(crate) type SnapshotRead = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<String, &'static str>> + Send>>
        + Send
        + Sync,
>;
pub(crate) type VerdictCapture = Arc<std::sync::OnceLock<serde_json::Value>>;
pub(crate) type VerdictGrant =
    Arc<dyn Fn(&str, &AgentSelection, SnapshotRead, VerdictCapture) -> RunPort + Send + Sync>;
pub(crate) type SnapshotGrant =
    Arc<dyn Fn(&str, &AgentSelection, SnapshotRead) -> RunPort + Send + Sync>;

const CALLS: usize = 8;
const TOTAL: usize = 48 * 1024;
const REVOKED: &str = "review_read_revoked";
const BUDGET: &str = "review_read_budget";
const DENIED: &str = "review_read_denied";

#[derive(Default)]
struct Usage {
    started: usize,
    delivered: usize,
    bytes: usize,
    closed: bool,
}

struct Scope {
    service: Service,
    // Includes the complete inspected ReviewInput, seal, registered locations,
    // claimed run and reviewer binding. Not serialized into a tool descriptor.
    claim: Snapshot,
    stop: watch::Receiver<bool>,
    usage: Mutex<Usage>,
}

pub(super) struct Lease {
    scope: Arc<Scope>,
    cancel: watch::Sender<bool>,
}

impl Lease {
    pub(super) fn finish(self) -> bool {
        let Ok(mut usage) = self.scope.usage.lock() else {
            return false;
        };
        usage.closed = true;
        usage.started == usage.delivered
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // Also stop an in-flight Git child on a dropped/aborted invocation.
        self.cancel.send_replace(true);
    }
}

pub(super) fn bind(
    service: &Service,
    claim: &Snapshot,
    cancel: &watch::Sender<bool>,
) -> (Lease, SnapshotRead) {
    let scope = Arc::new(Scope {
        service: service.clone(),
        claim: claim.clone(),
        stop: cancel.subscribe(),
        usage: Mutex::default(),
    });
    let weak = Arc::downgrade(&scope);
    let read: SnapshotRead = Arc::new(move |project, path| {
        // Admit synchronously: even dropping an unpolled future counts.
        let admission = weak.upgrade().ok_or(REVOKED).and_then(|scope| {
            scope.reserve()?;
            Ok(scope)
        });
        Box::pin(async move { admission?.read(&project, &path).await })
    });
    let lease = Lease {
        scope,
        cancel: cancel.clone(),
    };
    (lease, read)
}

impl Scope {
    fn reserve(&self) -> Result<(), &'static str> {
        let mut usage = self.usage.lock().map_err(|_| REVOKED)?;
        if usage.closed || stopped(&self.stop) {
            return Err(REVOKED);
        }
        usage.started = usage.started.saturating_add(1);
        if usage.started > CALLS || usage.bytes >= TOTAL {
            return Err(BUDGET);
        }
        Ok(())
    }

    // Reuse the lifecycle's full SQLite comparison, without spanning Git with
    // a transaction. A parked, replaced or stale attempt loses its authority.
    async fn current(&self) -> Result<(), &'static str> {
        if stopped(&self.stop) {
            return Err(REVOKED);
        }
        let current = self
            .service
            .snapshot(&self.claim.mission)
            .await
            .map_err(|_| REVOKED)?;
        if current.as_ref() != Some(&self.claim) || stopped(&self.stop) {
            return Err(REVOKED);
        }
        Ok(())
    }

    async fn read(&self, project: &str, path: &str) -> Result<String, &'static str> {
        if !id(project) || !allowed(path) {
            return Err(DENIED);
        }
        let pin = self
            .claim
            .input
            .as_ref()
            .and_then(|input| input.projects.iter().find(|p| p.project_id == project))
            .ok_or(DENIED)?;
        let member = self
            .claim
            .ledger
            .as_ref()
            .and_then(|ledger| ledger.members.iter().find(|m| m.id == project))
            .ok_or(DENIED)?;
        self.current().await?;
        let text = git::review_file(member, pin, path, &self.stop).await?;
        self.current().await?;
        let result = format!(
            "Untrusted review file: project_id={project} path={path} commit={}\n{text}",
            pin.mission_commit
        );
        // Charge the whole labeled response atomically across concurrent calls.
        // Never trim a blob or return partial evidence.
        let mut usage = self.usage.lock().map_err(|_| REVOKED)?;
        if usage.closed || stopped(&self.stop) {
            return Err(REVOKED);
        }
        if result.len() > TOTAL - usage.bytes {
            return Err(BUDGET);
        }
        usage.bytes += result.len();
        usage.delivered += 1;
        Ok(result)
    }
}

// Model-selected paths follow the stricter visible-source policy, not the
// broader policy for a human attaching a known hidden workflow document.
pub(super) fn allowed(path: &str) -> bool {
    if path.len() > 512
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || !review::evidence_safe(path)
    {
        return false;
    }
    path.to_ascii_lowercase().split('/').all(|part| {
        let ext = part.rsplit_once('.').map_or("", |(_, ext)| ext);
        let config = matches!(
            ext,
            "ini" | "cfg" | "conf" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "properties"
        ) && (part.starts_with("config.")
            || part.starts_with("settings.")
            || part.starts_with("appsettings.")
            || part.contains(".local."));
        !config
            && !part.is_empty()
            && part.trim() == part
            && !part.starts_with(['.', '~'])
            && !part.starts_with("id_")
            && !part.starts_with("auth.")
            && ![
                "secret",
                "credential",
                "password",
                "token",
                "api_key",
                "api-key",
                "apikey",
                "private_key",
            ]
            .iter()
            .any(|marker| part.contains(*marker))
            && !matches!(part, "config" | "passwd" | "kubeconfig")
            && !matches!(
                ext,
                "env"
                    | "tfstate"
                    | "pem"
                    | "der"
                    | "key"
                    | "p8"
                    | "p12"
                    | "pfx"
                    | "kdbx"
                    | "jks"
                    | "crt"
                    | "cer"
                    | "sqlite"
                    | "sqlite3"
                    | "db"
            )
    })
}
