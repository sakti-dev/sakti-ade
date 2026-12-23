//! Worker-only, one launch and at most one prompt. Everything here is
//! private to the locked Host; a provider cannot submit one of these events.
use super::{
    CompletedChatTurn, Service, WorkerPort, WorkerRun, restricted,
    store::{self, Job},
};
use crate::{
    builds::git, harnesses::Harnesses, lifecycle_contract::PermissionMode, work_slices::store::uuid,
};
use reylo::sqlx::{self, Row as _, SqliteConnection};
use sha2::{Digest, Sha256};

fn invalid_query() -> sqlx::Error {
    sqlx::Error::Protocol("invalid worker native resume query".into())
}

fn to_i64(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

fn to_u64(value: i64) -> sqlx::Result<u64> {
    u64::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::oneshot;

#[path = "../../harnesses/providers/antigravity/worker/resume.rs"]
pub(crate) mod antigravity;
#[path = "native_evidence.rs"]
pub(crate) mod evidence;

type Checked<T> = Result<T, &'static str>;
const STALE: &str = "stale_state";
const REAP: &str = "reap_unconfirmed";
const POLICY: &str = "policy_unsupported";

// These are local verifier functions, not flags from a handshake. Installation
// includes the pinned payload and non-secret account identity. The second
// digest binds the effective (not merely requested) model/options/tool mode.
// The store verifier must attest to session-only content and the exact ID.
// Missing requires independent, adapter-specific proof, not an RPC error string.
#[derive(Clone, Copy)]
pub(crate) struct Verified {
    pub install: [u8; 32],
    pub policy: [u8; 32],
    pub requires_principal: bool,
    pub first_session_pending: bool,
    pub session: fn(&WorkerRun, &Path, &str) -> bool,
    pub missing: fn(&WorkerRun, &Path, &str) -> bool,
}

// Register one reviewed provider/mode pair as a unit. Never retrieve a port
// from an independent map after its verifier has granted a native turn.
#[derive(Clone)]
pub(crate) struct Registration {
    pub agent: &'static str,
    pub mode: PermissionMode,
    pub verified: fn(&Harnesses, &WorkerRun) -> Option<Verified>,
    pub port: Arc<dyn Fn(Harnesses, PathBuf) -> WorkerPort + Send + Sync>,
}

type Scope = fn(&Path, &str) -> io::Result<Option<bool>>;
struct Registry {
    harnesses: Harnesses,
    entries: Vec<Registration>,
}

#[derive(Clone)]
pub(crate) struct Gate {
    pub scope: Scope,
    registry: Option<Arc<Registry>>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            scope: crate::harnesses::worker_scope_proven_empty,
            registry: None,
        }
    }
}

impl Gate {
    pub(crate) fn with_registration(harnesses: Harnesses, entry: Registration) -> Self {
        Self::with_registrations(harnesses, vec![entry])
    }

    pub(crate) fn with_registrations(harnesses: Harnesses, entries: Vec<Registration>) -> Self {
        Self {
            registry: Some(Arc::new(Registry { harnesses, entries })),
            ..Self::default()
        }
    }

    fn registration(&self, run: &WorkerRun) -> Option<(&Registry, &Registration)> {
        let registry = self.registry.as_deref()?;
        let entry = registry.entries.iter().find(|entry| {
            entry.agent == run.selection.configuration.agent_id && entry.mode == run.permission_mode
        })?;
        Some((registry, entry))
    }

    fn verified(&self, run: &WorkerRun) -> Option<Verified> {
        let (registry, entry) = self.registration(run)?;
        (entry.verified)(&registry.harnesses, &run.native_input())
    }
}

impl WorkerRun {
    // No native adapter callback gets historical text from the job. Only
    // Prompt may provide it, after the missing-session grant is consumed.
    pub(super) fn native_input(&self) -> Self {
        let mut input = self.clone();
        if let Some(turn) = &mut input.follow_up {
            turn.prior.clear();
        }
        input
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Binding {
    operation: String,
    generation: u64,
    id: String,
    fingerprint: String,
    clean: bool,
    selection: Option<sakti_protocol::AgentSelection>,
    epoch: Option<String>,
    adapter: String,
    stopped: bool,
    pub(super) recovery: Option<String>,
    completed_scripts: Option<u64>,
    completed_vibe_scripts: Option<std::collections::BTreeSet<String>>,
}

#[cfg(test)]
pub(crate) const TIMEOUT_SCHEMA: &str =
    include_str!("../../../tests/fixtures/schema/worker-timeout-resume.sql");

pub(super) async fn timeout_installed(c: &mut SqliteConnection) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='worker_native_timeout_recoveries')",
    )
    .fetch_one(c)
    .await
}

pub(super) async fn binding(
    c: &mut SqliteConnection,
    run: &WorkerRun,
) -> sqlx::Result<Option<Binding>> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='worker_native_dispatches')",
    )
    .fetch_one(&mut *c)
    .await?
    {
        // Standalone fixtures omit migrations. Never downgrade a broken v15.
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut *c)
            .await?;
        return if version >= 15 {
            Err(invalid_query())
        } else {
            Ok(None)
        };
    }
    // Start with the latest dispatch. A dirty or interrupted newer operation
    // must not revive an older turn.
    let row = sqlx::query(
        "SELECT d.operation_id,d.generation,d.native_id,d.fingerprint,
            coalesce(r.dispatch='dispatched' AND r.reaped=1
            AND r.process_group IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM worker_runs n WHERE n.attempt_id=d.attempt_id
              AND n.generation>d.generation AND n.operation_id!=?1
              AND (n.reaped=0 OR n.dispatch!='not_dispatched')),0),
            coalesce(r.error_code IS NULL AND b.clean_oid=a.clean_oid
              AND a.state IN ('open','closing'),0),
            CASE WHEN r.error_code='runtime_timeout' AND d.adapter IN ('pi','codex','mistral-vibe')
              AND a.attempt_id IS NULL THEN b.clean_oid END, coalesce(m.selection,k.selection_json),
              m.session_epoch,d.adapter,
              coalesce(r.error_code='user_cancelled' AND h.clean_oid=a.clean_oid,0)
         FROM worker_native_dispatches d
         LEFT JOIN worker_runs r USING(attempt_id,operation_id,generation)
         LEFT JOIN worker_native_boundaries b USING(attempt_id,operation_id,generation)
         LEFT JOIN worker_chat_attempts a USING(attempt_id)
         LEFT JOIN worker_operation_models m USING(operation_id)
         LEFT JOIN worker_stop_boundaries h USING(operation_id)
         JOIN worker_control k USING(attempt_id)
         WHERE d.attempt_id=?2 ORDER BY d.generation DESC LIMIT 1",
    )
    .bind(&run.operation_id)
    .bind(&run.attempt.attempt_id)
    .fetch_optional(&mut *c)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let mut binding = Binding {
        operation: row.try_get(0)?,
        generation: to_u64(row.try_get(1)?)?,
        id: row.try_get(2)?,
        fingerprint: row.try_get(3)?,
        clean: row.try_get(5)?,
        selection: row
            .try_get::<Option<String>, _>(7)?
            .map(store::parse)
            .transpose()?,
        epoch: row.try_get(8)?,
        adapter: row.try_get(9)?,
        stopped: row.try_get(10)?,
        recovery: None,
        completed_scripts: None,
        completed_vibe_scripts: None,
    };
    let reaped: bool = row.try_get(4)?;
    let tip: Option<String> = row.try_get(6)?;
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(
            SELECT 1 FROM worker_runs r JOIN worker_operation_models m USING(operation_id)
            WHERE r.attempt_id=? AND r.generation>? AND r.dispatch='dispatched'
              AND m.session_epoch=r.operation_id AND m.session_epoch IS NOT ?
              AND NOT EXISTS(SELECT 1 FROM worker_native_dispatches n WHERE n.operation_id=r.operation_id)
        )",
    )
    .bind(&run.attempt.attempt_id)
    .bind(to_i64(binding.generation)?)
    .bind(binding.epoch.as_deref())
    .fetch_one(&mut *c)
    .await?
    {
        return Ok(None);
    }
    if reaped
        && let Some(tip) = tip
        && timeout_installed(&mut *c).await?
    {
        binding.recovery = sqlx::query_scalar(
            "SELECT clean_oid FROM worker_native_timeout_recoveries
             WHERE operation_id=? AND clean_oid=?",
        )
        .bind(&binding.operation)
        .bind(&tip)
        .fetch_optional(&mut *c)
        .await?;
        if binding.recovery.is_some() {
            let has_scripts: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='codemode_runs' AND type='table')",
            )
            .fetch_one(&mut *c)
            .await?;
            binding.completed_scripts = if has_scripts {
                let count: Option<i64> = sqlx::query_scalar(
                    "SELECT CASE WHEN count(*)=count(ended_ms) AND
                       count(*)=count(CASE WHEN status='completed' THEN 1 END)
                       THEN count(*) END FROM codemode_runs WHERE scope='worker' AND turn_id=?",
                )
                .bind(&binding.operation)
                .fetch_one(&mut *c)
                .await?;
                count.map(to_u64).transpose()?
            } else {
                Some(0)
            };
            if binding.adapter == "mistral-vibe" && binding.completed_scripts.is_some() {
                binding.completed_vibe_scripts = Some(if has_scripts {
                    let ids: Vec<String> = sqlx::query_scalar(
                        "SELECT script_id FROM codemode_runs WHERE scope='worker' AND turn_id=?",
                    )
                    .bind(&binding.operation)
                    .fetch_all(&mut *c)
                    .await?;
                    ids.into_iter().collect()
                } else {
                    Default::default()
                });
            }
        }
    }
    binding.clean = reaped && (binding.clean || binding.stopped || binding.recovery.is_some());
    Ok(Some(binding))
}

fn private(path: &Path) -> bool {
    git::exact(path).is_ok()
        && path.symlink_metadata().is_ok_and(|m| {
            // SAFETY: geteuid has no arguments or memory preconditions.
            m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o7777 == 0o700
        })
}

// Never recreate a vanished store to manufacture "not found" evidence.
// This directory is not an adapter HOME. No credential or configuration
// material is written by the Host, and no path comes from a provider.
fn directory(run: &WorkerRun, fresh: bool) -> Checked<PathBuf> {
    let id = &run.attempt.attempt_id;
    if uuid(id).as_ref() != Some(id) || git::exact(&run.data_root).is_err() {
        return Err(STALE);
    }
    let root = run.data_root.join("worker-native");
    let attempt = root.join(id);
    let dir = match &run.native_epoch {
        Some(epoch) if uuid(epoch).as_ref() == Some(epoch) && private(&attempt) => {
            root.join(format!("{id}-{epoch}"))
        }
        Some(_) => return Err(POLICY),
        None => attempt,
    };
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    if fresh
        && let Err(e) = builder.create(&root)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(POLICY);
    }
    if !private(&root) {
        return Err(POLICY);
    }
    if fresh
        && let Err(error) = builder.create(&dir)
        && !(error.kind() == io::ErrorKind::AlreadyExists
            && evidence::vacant_pi_codemode_store(run, &dir))
    {
        return Err(POLICY);
    }
    if !private(&dir) {
        return Err(POLICY);
    }
    Ok(dir)
}

pub(crate) fn matches_store(run: &WorkerRun, store: &Path) -> bool {
    directory(run, false).is_ok_and(|dir| dir.as_os_str() == store.as_os_str())
}

fn fingerprint(job: &Job, trusted: Verified, dir: &Path) -> Checked<String> {
    let run = &job.run;
    let bytes = serde_json::to_vec(&(
        "sakti.worker.native.v1",
        &run.build,
        &run.attempt,
        &run.selection,
        run.permission_mode,
        &run.specification,
        &run.slice,
        &run.cwd,
        &job.pin,
        &job.branch,
        &job.directory,
        dir,
        git::stamp(dir).map_err(|_| STALE)?,
        trusted.install,
        trusted.policy,
    ))
    .map_err(|_| STALE)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(crate) fn token(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        && id != "."
        && id != ".."
}

pub(crate) enum Request {
    Open,
    Principal([u8; 32]),
    Missing {
        id: String,
    },
    Ready {
        id: String,
        policy: [u8; 32],
        bridge_context: Option<String>,
    },
}

// No Debug/Serialize: the thread identity and private location must not leak.
pub(crate) enum Response {
    Open {
        store: PathBuf,
        restore: Option<String>,
    },
    Replacement,
    PrincipalAccepted,
    Prompt {
        history: Option<Vec<CompletedChatTurn>>,
    },
    Recover {
        commit: String,
    },
}

pub(crate) fn worker_message(
    run: &WorkerRun,
    task: &serde_json::Value,
    response: Response,
) -> Result<String, sakti_runtime_contract::RunErrorCode> {
    use sakti_runtime_contract::RunErrorCode as E;
    match response {
        Response::Recover { commit } => Ok(format!(
            r#"Continue the assigned Work Slice from the retained conversation at commit {commit}. Inspect the current state and avoid repeating completed edits or commands. When the slice is ready, call sakti_codemode with a descriptive label and code such as `return await worker.complete({{report: "Describe what changed and any checks you ran."}});`. The Host checkpoints the worktree. Leave Git writes to the Host."#
        )),
        Response::Prompt { history } => {
            let encoded = task["text"]
                .as_str()
                .and_then(|text| text.strip_prefix("Current user message (JSON string): "))
                .ok_or(E::Protocol)?;
            let base = serde_json::from_str(encoded).map_err(|_| E::Protocol)?;
            run.prompt_with_native(base, history)
        }
        _ => Err(E::PolicyUnsupported),
    }
}

pub(crate) struct Negotiation {
    pub operation: String,
    pub request: Request,
    pub ack: oneshot::Sender<Response>,
}
impl std::fmt::Debug for Negotiation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeNegotiation")
    }
}

#[derive(Clone)]
pub(super) struct Turn {
    operation: String,
    missing: bool,
    fingerprint: String,
    previous_fingerprint: String,
    handoff: bool,
    dir: PathBuf,
    opened: bool,
    replacing: bool,
    ready: Option<String>,
    principal: Option<[u8; 32]>,
}

impl Turn {
    fn committed_fingerprint(&self) -> String {
        self.bind_principal(&self.fingerprint)
    }

    fn bind_principal(&self, fingerprint: &str) -> String {
        let Some(principal) = self.principal else {
            return fingerprint.to_owned();
        };
        let mut digest = Sha256::new();
        digest.update(b"sakti.worker.remote-principal.v1");
        digest.update(fingerprint.as_bytes());
        digest.update(principal);
        format!("{:x}", digest.finalize())
    }

    // Check accumulated output too: a provider could split a private value
    // between deltas. Never expose a native handle, even on a failed reply.
    pub(super) async fn public(
        &self,
        c: &mut SqliteConnection,
        job: &Job,
        text: &str,
    ) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT instr(output||?1,?2)=0 AND instr(output||?1,?3)=0
               AND (?4 IS NULL OR instr(output||?1,?4)=0)
             FROM worker_runs WHERE operation_id=?5 AND attempt_id=?6 AND generation=?7
               AND reaped=0 AND dispatch='dispatched'",
        )
        .bind(text)
        .bind(self.ready.as_ref().ok_or_else(invalid_query)?)
        .bind(self.dir.to_str().ok_or_else(invalid_query)?)
        .bind(job.binding.as_ref().map(|b| b.id.as_str()))
        .bind(&job.run.operation_id)
        .bind(&job.run.attempt.attempt_id)
        .bind(to_i64(job.generation)?)
        .fetch_one(c)
        .await
    }
}

fn empty(probe: Scope, run: &WorkerRun, operation: &str) -> Checked<()> {
    match probe(&run.data_root, operation) {
        Ok(Some(true)) => Ok(()),
        _ => Err(REAP),
    }
}

impl Gate {
    pub(super) fn prepare(&self, job: &Job) -> Checked<Option<Turn>> {
        let run = &job.run;
        let handoff = job
            .binding
            .as_ref()
            .is_some_and(|old| old.epoch != run.native_epoch);
        #[cfg(test)]
        if let Some(case) = super::conformance::LIVE.get()
            && (case.attempt != run.attempt.attempt_id
                || case.agent != run.selection.configuration.agent_id
                || case.mode != run.permission_mode
                || run.answer.is_some()
                || run.checkpoint.is_some()
                || (job.binding.is_none() && run.follow_up.is_some()))
        {
            return Err(POLICY);
        }
        if let Some(old) = &job.binding {
            empty(self.scope, run, &old.operation)?;
            if !old.clean
                || old.generation >= job.generation
                || !token(&old.id)
                || (run.follow_up.is_some() == old.recovery.is_some())
                || run.answer.is_some()
                || run.checkpoint.is_some()
                || (handoff
                    && ((old.adapter == run.selection.configuration.agent_id && !old.stopped)
                        || run.native_epoch.as_deref() != Some(run.operation_id.as_str())
                        || (old.adapter != run.selection.configuration.agent_id
                            && run.permission_mode != PermissionMode::FullAccess)
                        || run
                            .follow_up
                            .as_ref()
                            .is_none_or(|chat| chat.prior.is_empty())))
                || (old.stopped && !handoff)
                || (!handoff && old.adapter != run.selection.configuration.agent_id)
            {
                return Err(STALE);
            }
        } else if job.previous_selection != run.selection {
            return Err(POLICY);
        } else if run.follow_up.is_some() || run.checkpoint.is_some() || run.answer.is_some() {
            // Pre-v15 chat and historical continuations keep their original path.
            return Ok(None);
        }
        if job
            .binding
            .as_ref()
            .is_some_and(|old| old.explicit_handoff(run))
        {
            return Ok(None);
        }
        let Some(trusted) = self.verified(run) else {
            #[cfg(test)]
            if super::conformance::LIVE.get().is_some() {
                return Err(POLICY);
            }
            return if job.binding.is_some() {
                Err(POLICY)
            } else {
                Ok(None)
            };
        };
        let dir = directory(run, job.binding.is_none() || handoff)?;
        if let Some(old) = &job.binding
            && old.recovery.is_some()
            && !recovery_matches(run, &dir, old)
        {
            return Err(POLICY);
        }
        let next_fingerprint = fingerprint(job, trusted, &dir)?;
        let mut previous_fingerprint = next_fingerprint.clone();
        let missing = if let Some(old) = &job.binding
            && !handoff
        {
            if let Some(previous) = &old.selection
                && previous != &run.selection
            {
                // Re-prove the source installation and configuration before
                // asking the same provider to resume with the destination model.
                let mut source = job.clone();
                source.run.selection = previous.clone();
                let source_proof = self.verified(&source.run).ok_or(POLICY)?;
                if previous.configuration.agent_id != run.selection.configuration.agent_id
                    || trusted.install != source_proof.install
                    || trusted.requires_principal != source_proof.requires_principal
                {
                    return Err(POLICY);
                }
                previous_fingerprint = fingerprint(&source, source_proof, &dir)?;
            }
            if !trusted.requires_principal && old.fingerprint != previous_fingerprint {
                return Err(POLICY);
            }
            absent(run, &dir, &old.id, trusted)?
        } else {
            false
        };
        if missing
            && (trusted.first_session_pending
                || job
                    .binding
                    .as_ref()
                    .is_some_and(|old| old.recovery.is_some()))
        {
            return Err(POLICY);
        }
        #[cfg(test)]
        if missing && super::conformance::LIVE.get().is_some() {
            return Err(POLICY);
        }
        Ok(Some(Turn {
            operation: run.operation_id.clone(),
            missing,
            fingerprint: next_fingerprint,
            previous_fingerprint,
            handoff,
            dir,
            opened: false,
            replacing: false,
            ready: None,
            principal: None,
        }))
    }

    // Called only after begin() has committed the exact running generation.
    // The registered verifier checks the current runtime installation.
    pub(super) async fn port(&self, job: &Job, turn: &Turn) -> Checked<WorkerPort> {
        let gate = self.clone();
        let job = job.clone();
        let turn = turn.clone();
        tokio::task::spawn_blocking(move || {
            let run = &job.run;
            let (registry, entry) = gate.registration(run).ok_or(POLICY)?;
            gate.evidence(&job, &turn, false)?;
            Ok((entry.port)(registry.harnesses.clone(), turn.dir))
        })
        .await
        .map_err(|_| "store_unavailable")?
    }

    pub(super) fn timeout_history(run: &WorkerRun, turn: &Turn) -> bool {
        turn.ready
            .as_deref()
            .is_some_and(|id| recovery_results(run, &turn.dir, id).is_some())
    }

    // A populated current receipt is necessary but not sufficient. The managed
    // launcher must independently verify actual PID membership at each barrier.
    pub(super) async fn verify(&self, job: &Job, turn: &Turn, reaped: bool) -> Checked<Verified> {
        let gate = self.clone();
        let saved = job.clone();
        let turn = turn.clone();
        // The live receipt probe can synchronously contact the user manager.
        // Do this outside the SQLite transaction and off the Tokio executor.
        tokio::task::spawn_blocking(move || gate.check(&saved, &turn, reaped))
            .await
            .map_err(|_| REAP)?
    }

    fn check(&self, job: &Job, turn: &Turn, reaped: bool) -> Checked<Verified> {
        let run = &job.run;
        if reaped {
            empty(self.scope, run, &run.operation_id)?;
        } else if !matches!(
            (self.scope)(&run.data_root, &run.operation_id),
            Ok(Some(false))
        ) {
            return Err(REAP);
        }
        self.evidence(job, turn, reaped)
    }

    fn evidence(&self, job: &Job, turn: &Turn, reaped: bool) -> Checked<Verified> {
        let run = &job.run;
        if run.operation_id != turn.operation {
            return Err(STALE);
        }
        if let Some(old) = &job.binding {
            empty(self.scope, run, &old.operation)?;
        }
        let trusted = self.verified(run).ok_or(POLICY)?;
        if !matches_store(run, &turn.dir)
            || fingerprint(job, trusted, &turn.dir)? != turn.fingerprint
        {
            return Err(POLICY);
        }
        // Do not reinterpret replaced, ambiguous or newly missing content as
        // the absence verified at prepare. Replacement creates a different ID.
        if let Some(id) = &turn.ready {
            // Some providers persist a new session during its first turn.
            // A clean boundary still requires the durable session after reap.
            if absent(run, &turn.dir, id, trusted)?
                && (reaped
                    || !trusted.first_session_pending
                    || (job.binding.is_some() && !turn.handoff))
            {
                return Err(POLICY);
            }
        } else if let Some(old) = &job.binding
            && !turn.replacing
            && !turn.handoff
            && absent(run, &turn.dir, &old.id, trusted)? != turn.missing
        {
            return Err(POLICY);
        }
        if let Some(old) = &job.binding
            && old.recovery.is_some()
            && !reaped
            && !recovery_matches(run, &turn.dir, old)
        {
            return Err(POLICY);
        }
        Ok(trusted)
    }
}

fn absent(run: &WorkerRun, dir: &Path, id: &str, trusted: Verified) -> Checked<bool> {
    let input = run.native_input();
    match (
        (trusted.session)(&input, dir, id),
        (trusted.missing)(&input, dir, id),
    ) {
        (true, false) => Ok(false),
        (false, true) => Ok(true),
        (present, missing) => {
            tracing::debug!(event = "worker_native_store_unverified", present, missing);
            Err(POLICY)
        }
    }
}

fn recovery_results(run: &WorkerRun, dir: &Path, id: &str) -> Option<u64> {
    match run.selection.configuration.agent_id.as_str() {
        "pi" => evidence::pi_codemode_results(run, dir, id),
        "codex" => evidence::codex_codemode_results(run, dir, id),
        "mistral-vibe" => {
            crate::harnesses::vibe_worker_results(run, dir, id).map(|ids| ids.len() as u64)
        }
        _ => None,
    }
}

fn recovery_matches(run: &WorkerRun, dir: &Path, old: &Binding) -> bool {
    if old.adapter == "mistral-vibe" {
        old.completed_vibe_scripts.is_some()
            && crate::harnesses::vibe_worker_results(run, dir, &old.id)
                == old.completed_vibe_scripts
    } else {
        old.completed_scripts.is_some()
            && recovery_results(run, dir, &old.id) == old.completed_scripts
    }
}

pub(super) async fn current(
    c: &mut SqliteConnection,
    job: &Job,
    launched: bool,
) -> sqlx::Result<bool> {
    Ok(store::valid(&mut *c, job, "running").await?
        && binding(&mut *c, &job.run).await? == job.binding
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM worker_runs WHERE operation_id=? AND attempt_id=?
             AND generation=? AND dispatch='unknown' AND reaped=0 AND (process_group IS NOT NULL)=?
             AND error_code IS NULL AND output='')",
        )
        .bind(&job.run.operation_id)
        .bind(&job.run.attempt.attempt_id)
        .bind(to_i64(job.generation)?)
        .bind(launched)
        .fetch_one(c)
        .await?)
}

impl Service {
    pub(super) async fn negotiate(
        &self,
        job: &Job,
        turn: &mut Turn,
        event: Negotiation,
        host: &git::Stop,
        local: &git::Stop,
    ) -> Checked<()> {
        let run = &job.run;
        if event.operation != run.operation_id
            || event.ack.is_closed()
            || turn.ready.is_some()
            || super::stopping(host)
            || super::stopping(local)
        {
            return Err(STALE);
        }
        let trusted = self.native.verify(job, turn, false).await?;
        let old = job
            .binding
            .as_ref()
            .filter(|_| !turn.handoff)
            .map(|b| b.id.as_str());
        let reply = match event.request {
            Request::Open if !turn.opened => Response::Open {
                store: turn.dir.clone(),
                restore: old.map(str::to_owned),
            },
            Request::Principal(principal)
                if turn.opened && trusted.requires_principal && turn.principal.is_none() =>
            {
                turn.principal = Some(principal);
                if job.binding.as_ref().is_some_and(|old| {
                    !turn.handoff
                        && old.fingerprint != turn.bind_principal(&turn.previous_fingerprint)
                }) {
                    return Err("auth_required");
                }
                Response::PrincipalAccepted
            }
            Request::Missing { id }
                if turn.opened
                    && turn.missing
                    && !turn.replacing
                    && old == Some(id.as_str())
                    && run
                        .follow_up
                        .as_ref()
                        .is_some_and(|chat| !chat.prior.is_empty())
                    && absent(run, &turn.dir, &id, trusted)? =>
            {
                Response::Replacement
            }
            Request::Ready {
                id,
                policy,
                bridge_context,
            } if turn.opened => {
                let expected = if run.permission_mode != PermissionMode::FullAccess {
                    Some(restricted::context(run, &job.directory).ok_or(POLICY)?)
                } else {
                    None
                };
                if !token(&id)
                    || policy != trusted.policy
                    || trusted.requires_principal != turn.principal.is_some()
                    || bridge_context != expected
                    || old.is_some_and(|previous| (id == previous) == turn.replacing)
                    || turn.missing != turn.replacing
                    || (absent(run, &turn.dir, &id, trusted)?
                        && (!trusted.first_session_pending || old.is_some()))
                {
                    return Err(POLICY);
                }
                turn.ready = Some(id);
                if let Some(commit) = job.binding.as_ref().and_then(|old| old.recovery.clone()) {
                    Response::Recover { commit }
                } else {
                    Response::Prompt {
                        history: if turn.replacing || turn.handoff {
                            Some(run.follow_up.as_ref().ok_or(STALE)?.prior.clone())
                        } else {
                            None
                        },
                    }
                }
            }
            _ => return Err(STALE),
        };
        let missing = matches!(&reply, Response::Replacement);
        let handoff = turn.handoff;
        let saved = job.clone();
        let gates = (host.clone(), local.clone());
        let accepted = self
            .write(async move |c| {
                if super::stopping(&gates.0)
                    || super::stopping(&gates.1)
                    || !current(&mut *c, &saved, true).await?
                {
                    return Ok(false);
                }
                if let Some(old) = &saved.binding
                    && !handoff
                {
                    if missing {
                        return Ok(sqlx::query(
                            "INSERT OR IGNORE INTO worker_native_missing
                         (previous_operation,attempt_id,operation_id,generation) VALUES(?,?,?,?)",
                        )
                        .bind(&old.operation)
                        .bind(&saved.run.attempt.attempt_id)
                        .bind(&saved.run.operation_id)
                        .bind(to_i64(saved.generation)?)
                        .execute(c)
                        .await?
                        .rows_affected()
                            == 1);
                    }
                    // A previous interrupted reconstruction cannot authorize a second open.
                    if sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM worker_native_missing
                     WHERE previous_operation=? AND operation_id!=?)",
                    )
                    .bind(&old.operation)
                    .bind(&saved.run.operation_id)
                    .fetch_one(c)
                    .await?
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
            .await
            .map_err(|_| "store_unavailable")?;
        if !accepted || super::stopping(host) || super::stopping(local) {
            return Err(STALE);
        }
        turn.opened = true;
        turn.replacing |= missing;
        event.ack.send(reply).map_err(|_| STALE)
    }
}

// This is the dispatch writer, not a second acknowledgement. Failure of
// either write aborts both. The reply is visible immediately after commit.
pub(super) async fn dispatch(
    c: &mut SqliteConnection,
    job: &Job,
    turn: Option<&Turn>,
) -> sqlx::Result<bool> {
    let run = &job.run;
    let chat = run.follow_up.is_some();
    if let Some(turn) = turn {
        if turn.operation != run.operation_id
            || turn.ready.is_none()
            || !current(&mut *c, job, true).await?
        {
            return Ok(false);
        }
    } else {
        let current = binding(&mut *c, run).await?;
        if !store::valid(&mut *c, job, "running").await?
            || current != job.binding
            || current
                .as_ref()
                .is_some_and(|old| !old.explicit_handoff(run))
        {
            return Ok(false);
        }
    }
    if sqlx::query(
        "UPDATE worker_runs SET dispatch='dispatched'
         WHERE operation_id=? AND dispatch='unknown' AND reaped=0
           AND (?=0 OR process_group IS NOT NULL)",
    )
    .bind(&run.operation_id)
    .bind(chat || job.workspace)
    .execute(&mut *c)
    .await?
    .rows_affected()
        != 1
    {
        return Ok(false);
    }
    if let Some(turn) = turn {
        let previous = job.binding.as_ref().filter(|_| !turn.handoff);
        let origin = previous.map(|_| {
            if turn.replacing {
                "transcript_rebuild"
            } else {
                "native_resume"
            }
        });
        sqlx::query(
            "INSERT INTO worker_native_dispatches(attempt_id,operation_id,generation,
             adapter,native_id,fingerprint,origin,previous_operation) VALUES(?,?,?,?,?,?,?,?)",
        )
        .bind(&run.attempt.attempt_id)
        .bind(&run.operation_id)
        .bind(to_i64(job.generation)?)
        .bind(&run.selection.configuration.agent_id)
        .bind(turn.ready.as_deref().ok_or_else(invalid_query)?)
        .bind(turn.committed_fingerprint())
        .bind(origin)
        .bind(previous.map(|previous| previous.operation.as_str()))
        .execute(c)
        .await?;
    }
    Ok(true)
}

// Called after chat::advance and the reap CAS, still in the same IMMEDIATE
// transaction. A successful port return alone can never publish a binding.
pub(super) async fn advance(
    c: &mut SqliteConnection,
    job: &Job,
    turn: &Turn,
    oid: &str,
) -> sqlx::Result<()> {
    if turn.operation != job.run.operation_id {
        return Err(invalid_query());
    }
    if sqlx::query(
        "INSERT INTO worker_native_boundaries(attempt_id,operation_id,generation,clean_oid)
         SELECT attempt_id,operation_id,generation,? FROM worker_native_dispatches
         WHERE attempt_id=? AND operation_id=? AND generation=? AND fingerprint=? AND native_id=?",
    )
    .bind(oid)
    .bind(&job.run.attempt.attempt_id)
    .bind(&job.run.operation_id)
    .bind(to_i64(job.generation)?)
    .bind(turn.committed_fingerprint())
    .bind(turn.ready.as_deref().ok_or_else(invalid_query)?)
    .execute(c)
    .await?
    .rows_affected()
        != 1
    {
        return Err(invalid_query());
    }
    Ok(())
}

impl Binding {
    fn explicit_handoff(&self, run: &WorkerRun) -> bool {
        self.clean
            && (self.stopped || self.adapter != run.selection.configuration.agent_id)
            && self.epoch != run.native_epoch
            && run.native_epoch.as_deref() == Some(run.operation_id.as_str())
            && run.permission_mode == PermissionMode::FullAccess
            && run
                .follow_up
                .as_ref()
                .is_some_and(|chat| !chat.prior.is_empty())
            && run.checkpoint.is_none()
            && run.answer.is_none()
    }

    pub(super) fn recovers(&self, operation: &str) -> bool {
        self.clean && !self.stopped && self.operation == operation && self.recovery.is_some()
    }
}
