//! Authority is reconstructed by the parent service, never from request or provider bytes.
use super::*;
use crate::{
    db,
    harnesses::toolkits::Submitted,
    plan::{
        continuity,
        native::{ContinuityState, NativePlan, PiPreOffer, SessionPosition},
    },
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode as Code, RunEvent, RunFailure, RunPurpose,
};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};
use tokio::sync::mpsc;
use uuid::Uuid;

pub(crate) struct Assignment {
    pub mission: String,
    pub selection: AgentSelection,
    pub authority: String,
    pub instructions: String,
    pub prompt: String,
}
impl Assignment {
    fn seal(&self, kind: &str, parent: &str) -> sqlx::Result<String> {
        let bytes = serde_json::to_vec(&(
            kind,
            parent,
            &self.mission,
            &self.selection,
            &self.authority,
            &self.instructions,
            &self.prompt,
        ))
        .map_err(|_| invalid_sqlx())?;
        Ok(digest(&bytes))
    }
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
const APPROVED_BASE: &str = "SELECT a.proposal_id,a.revision,a.brief_json,b.build_id,b.revision,b.specification,
        r.origin,r.source_turn_id,r.content FROM mission_approvals a JOIN mission_delivery_gate g USING(mission_id)
        JOIN build_authorizations b ON b.mission_id=a.mission_id AND b.build_id=g.build_id
        JOIN specify_approvals p ON p.mission_id=a.mission_id AND p.revision=b.revision
        JOIN specify_revisions r ON r.mission_id=p.mission_id AND r.revision=p.revision
        WHERE a.mission_id=? AND b.revision=g.spec_revision AND b.revision=g.approved_revision AND b.state='ready'";
const APPROVED_MEMBERS: &str = "SELECT m.project_id,m.project_json,p.location,p.base_commit,p.base_branch,p.path,p.directory_id
        FROM mission_members m JOIN build_members p ON p.project_id=m.project_id AND p.build_id=?2
        WHERE m.mission_id=?1 AND p.state='ready' ORDER BY m.ordinal";
const APPROVED_EXPECTED: &str = "SELECT COUNT(*) FROM mission_members WHERE mission_id=?";
const APPROVED_REFS: &str = "SELECT r.ordinal,r.reference_id,r.metadata_json,r.content,r.sha256
        FROM specify_revision_references r JOIN build_authorizations b ON b.mission_id=r.mission_id AND b.revision=r.revision
        WHERE b.build_id=? ORDER BY r.ordinal";

fn int_sqlx<T>(value: i64) -> sqlx::Result<T>
where
    T: TryFrom<i64, Error = std::num::TryFromIntError>,
{
    T::try_from(value).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

/// Fingerprint persisted inputs, including changes which preserve human-readable summaries.
pub(crate) async fn approved_inputs_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
) -> sqlx::Result<Option<String>> {
    type ApprovedBaseRow = (
        String,
        i64,
        String,
        String,
        i64,
        String,
        String,
        Option<String>,
        String,
    );
    let base: Option<ApprovedBaseRow> = sqlx::query_as(APPROVED_BASE)
        .bind(mission)
        .fetch_optional(&mut *db)
        .await?;
    let Some((
        proposal_id,
        proposal_rev,
        brief_json,
        build,
        build_rev,
        specification,
        origin,
        source_turn_id,
        content,
    )) = base
    else {
        return Ok(None);
    };
    let b = json!([
        proposal_id,
        int_sqlx::<u32>(proposal_rev)?,
        brief_json,
        int_sqlx::<u32>(build_rev)?,
        specification,
        origin,
        source_turn_id,
        content
    ]);
    let member_rows: Vec<(String, String, String, String, String, String, String)> =
        sqlx::query_as(APPROVED_MEMBERS)
            .bind(mission)
            .bind(&build)
            .fetch_all(&mut *db)
            .await?;
    let members: Vec<Value> = member_rows
        .into_iter()
        .map(|(a, b, c, d, e, f, g)| json!([a, b, c, d, e, f, g]))
        .collect();
    let expected: i64 = sqlx::query_scalar(APPROVED_EXPECTED)
        .bind(mission)
        .fetch_one(&mut *db)
        .await?;
    let expected: usize = int_sqlx(expected)?;
    if members.is_empty() || members.len() != expected {
        return Ok(None);
    }
    let ref_rows: Vec<(i64, String, String, String, String)> = sqlx::query_as(APPROVED_REFS)
        .bind(&build)
        .fetch_all(&mut *db)
        .await?;
    let refs: Vec<(usize, String, String, String, String)> = ref_rows
        .into_iter()
        .map(|(ordinal, reference_id, metadata_json, content, sha)| {
            Ok((
                int_sqlx(ordinal)?,
                reference_id,
                metadata_json,
                sha,
                digest(content.as_bytes()),
            ))
        })
        .collect::<sqlx::Result<Vec<_>>>()?;
    if refs.iter().enumerate().any(|(i, r)| i != r.0 || r.3 != r.4) {
        return Ok(None);
    }
    let bytes = serde_json::to_vec(&(build, b, members, refs)).map_err(|_| invalid_sqlx())?;
    Ok(Some(digest(&bytes)))
}
type ExternalCheck =
    fn(PathBuf, String, bool, watch::Receiver<bool>) -> Pin<Box<dyn Future<Output = bool> + Send>>;
pub(crate) type AssignmentFn =
    for<'a> fn(
        &'a mut SqliteConnection,
        &'a str,
        bool,
    ) -> Pin<Box<dyn Future<Output = sqlx::Result<Option<Assignment>>> + Send + 'a>>;
pub(crate) type PublishFn =
    for<'a> fn(
        &'a mut SqliteConnection,
        &'a str,
        &'a Value,
    ) -> Pin<Box<dyn Future<Output = sqlx::Result<()>> + Send + 'a>>;
#[derive(Clone, Copy)]
pub(crate) struct Owner {
    pub external: Option<ExternalCheck>,
    pub assignment: AssignmentFn,
    pub submission: fn(Submitted) -> Submission,
    pub publish: PublishFn,
}
#[derive(Clone, Copy)]
pub(crate) struct Owners {
    pub worker: Owner,
    pub merge: Owner,
}
pub(crate) fn install(host: &Harnesses, owners: Owners) -> Result<(), String> {
    host.0
        .assessment_owners
        .set(owners)
        .map_err(|_| "Assessment owners already installed".into())
}
impl Owners {
    pub(super) fn get(&self, kind: &str) -> sqlx::Result<Owner> {
        match kind {
            "worker" => Ok(self.worker),
            "merge" => Ok(self.merge),
            _ => Err(invalid_sqlx()),
        }
    }
}
pub(super) fn invalid_sqlx() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid assessment state".into())
}
pub(super) fn db_path(root: &Path) -> PathBuf {
    root.join("host.sqlite3")
}
pub(super) fn uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|x| {
        x.get_version_num() == 4 && x.get_variant() == uuid::Variant::RFC4122 && x.to_string() == s
    })
}
pub(super) fn stopping(stop: &watch::Receiver<bool>) -> bool {
    *stop.borrow() || stop.has_changed().is_err()
}
pub(super) fn failed(dispatched: bool) -> RunFailure {
    RunFailure {
        code: Code::Unavailable,
        dispatch: if dispatched {
            DispatchState::Dispatched
        } else {
            DispatchState::NotDispatched
        },
    }
}
#[derive(Clone)]
pub(super) struct Attempt {
    pub target: String,
    pub parent: String,
    pub kind: String,
    pub mission: String,
    pub seal: String,
    pub selection: AgentSelection,
    pub directory: String,
    pub physical: String,
    pub state: String,
    pub successor: bool,
    pub witness: Option<String>,
}
const LOAD_ATTEMPT: &str =
    "SELECT s.id,s.parent,s.kind,s.mission,s.seal,s.selection,s.cwd_identity,
            a.id,a.state,a.previous IS NOT NULL,a.witness FROM assessment_sessions s
            JOIN assessment_attempts a ON a.id=s.active AND a.session=s.id WHERE s.id=?";

impl Attempt {
    pub async fn load_sqlx(db: &mut SqliteConnection, target: &str) -> sqlx::Result<Option<Self>> {
        if !uuid(target) {
            return Ok(None);
        }
        type AttemptRow = (
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            bool,
            Option<String>,
        );
        let row: Option<AttemptRow> = sqlx::query_as(LOAD_ATTEMPT)
            .bind(target)
            .fetch_optional(db)
            .await?;
        let Some((
            target,
            parent,
            kind,
            mission,
            seal,
            selection,
            directory,
            physical,
            state,
            successor,
            witness,
        )) = row
        else {
            return Ok(None);
        };
        if !uuid(&physical) || !uuid(&parent) {
            return Err(invalid_sqlx());
        }
        Ok(Some(Self {
            target,
            parent,
            kind,
            mission,
            seal,
            selection: serde_json::from_str(&selection).map_err(|_| invalid_sqlx())?,
            directory,
            physical,
            state,
            successor,
            witness,
        }))
    }
    pub async fn assignment_sqlx(
        &self,
        db: &mut SqliteConnection,
        owners: &Owners,
        parked: bool,
    ) -> sqlx::Result<Option<Assignment>> {
        let owner = owners.get(&self.kind)?;
        let Some(a) = (owner.assignment)(&mut *db, &self.parent, parked).await? else {
            return Ok(None);
        };
        if a.mission != self.mission
            || a.selection != self.selection
            || a.seal(&self.kind, &self.parent)? != self.seal
            || !crate::agents::plan_runtime_enabled(db, &self.selection.configuration.agent_id)
                .await?
        {
            return Ok(None);
        }
        Ok(Some(a))
    }
    pub async fn pins(
        &self,
        root: PathBuf,
        owners: Owners,
        parked: bool,
        stop: watch::Receiver<bool>,
    ) -> bool {
        match owners.get(&self.kind) {
            Ok(Owner {
                external: Some(check),
                ..
            }) => check(root, self.parent.clone(), parked, stop).await,
            Ok(_) => !stopping(&stop),
            Err(_) => false,
        }
    }
    pub fn cwd(&self, root: &Path) -> PathBuf {
        root.join(if self.kind == "merge" {
            "proposal-cwd"
        } else {
            "leader-cwd"
        })
        .join(&self.target)
    }
    pub fn path_ok(&self, root: &Path) -> bool {
        directory(&self.cwd(root)).as_deref() == Some(self.directory.as_str())
    }
}
fn directory(path: &Path) -> Option<String> {
    crate::harnesses::roles::private_empty(path).ok()?;
    let m = path.symlink_metadata().ok()?;
    Some(format!("{}:{}", m.dev(), m.ino()))
}
pub(super) async fn current_sqlx(
    db: &mut SqliteConnection,
    owners: &Owners,
    physical: &str,
    target: &str,
    selection: &AgentSelection,
) -> sqlx::Result<bool> {
    let Some(a) = Attempt::load_sqlx(&mut *db, target).await? else {
        return Ok(false);
    };
    if a.physical != physical || a.state != "running" || a.selection != *selection {
        return Ok(false);
    }
    Ok(a.assignment_sqlx(db, owners, a.successor).await?.is_some())
}
#[derive(Clone)]
pub(super) struct Task {
    pub root: PathBuf,
    pub owners: Owners,
    pub a: Attempt,
}
impl Task {
    pub(super) async fn submit(
        &self,
        args: Value,
        stop: watch::Receiver<bool>,
    ) -> Result<(), String> {
        let t = self.clone();
        db::write_sqlite(&db_path(&self.root), db::Policy::Delivery, async move |tx| {
            if stopping(&stop)
                || !current_sqlx(&mut *tx, &t.owners, &t.a.physical, &t.a.target, &t.a.selection)
                    .await?
                || sqlx::query(
                    "UPDATE assessment_attempts SET submission=? WHERE id=? AND state='running' AND submission IS NULL",
                )
                .bind(args.to_string())
                .bind(&t.a.physical)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                    != 1
            {
                return Err(invalid_sqlx());
            }
            Ok(())
        })
        .await
        .map_err(|_| "Assessment submission rejected".into())
    }
}
pub(super) fn initial(
    host: Harnesses,
    owners: Owners,
    frozen: RunRequest,
    mission: String,
    value: Submission,
) -> RunPort {
    let sink = value.result; // descriptor and validation are reconstructed by the internal role owner.
    Arc::new(move |req, tx, stop| {
        let (host, frozen, mission, sink) =
            (host.clone(), frozen.clone(), mission.clone(), sink.clone());
        Box::pin(async move {
            if req.attempt_id != frozen.attempt_id
                || req.selection != frozen.selection
                || req.purpose != frozen.purpose
                || req.instructions != frozen.instructions
                || req.prompt != frozen.prompt
                || !req.history.is_empty()
                || req.data_dir != host.root()
                || !uuid(&req.attempt_id)
                || stopping(&stop)
            {
                return Err(failed(false));
            }
            let root = host.root();
            let kind = match req.purpose {
                RunPurpose::Proposal => "merge",
                RunPurpose::Specify => "worker",
                _ => return Err(failed(false)),
            };
            let id = Uuid::new_v4().to_string();
            let physical = Uuid::new_v4().to_string();
            let dir_id = {
                let data = root.clone();
                let id = id.clone();
                tokio::task::spawn_blocking(move || {
                    let base = data.join(if kind == "merge" {
                        "proposal-cwd"
                    } else {
                        "leader-cwd"
                    });
                    if base.canonicalize().ok().as_ref() != Some(&base) {
                        return Err(());
                    }
                    let path = base.join(&id);
                    std::fs::DirBuilder::new()
                        .mode(0o700)
                        .create(&path)
                        .map_err(|_| ())?;
                    directory(&path).ok_or(())
                })
                .await
                .map_err(|_| failed(false))?
                .map_err(|_| failed(false))?
            };
            let owner = owners.get(kind).map_err(|_| failed(false))?;
            let stopped = stop.clone();
            let attempt =
                db::write_sqlite(&db_path(&root), db::Policy::Delivery, async move |tx| {
                    let Some(a) = (owner.assignment)(&mut *tx, &req.attempt_id, false).await?
                    else {
                        return Err(invalid_sqlx());
                    };
                    if stopping(&stopped)
                        || a.mission != mission
                        || a.selection != req.selection
                        || a.instructions != req.instructions
                        || a.prompt != req.prompt
                        || !crate::agents::plan_runtime_enabled(
                            &mut *tx,
                            &req.selection.configuration.agent_id,
                        )
                        .await?
                    {
                        return Err(invalid_sqlx());
                    }
                    let seal = a.seal(kind, &req.attempt_id)?;
                    let selection_json =
                        serde_json::to_string(&req.selection).map_err(|_| invalid_sqlx())?;
                    sqlx::query(
                        "INSERT INTO assessment_sessions(id,parent,kind,mission,seal,selection,cwd_identity,active) VALUES(?,?,?,?,?,?,?,?)",
                    )
                    .bind(&id)
                    .bind(&req.attempt_id)
                    .bind(kind)
                    .bind(&mission)
                    .bind(&seal)
                    .bind(&selection_json)
                    .bind(&dir_id)
                    .bind(&physical)
                    .execute(&mut *tx)
                    .await?;
                    sqlx::query(
                        "INSERT INTO assessment_attempts(id,session,state) VALUES(?,?,'reserved')",
                    )
                    .bind(&physical)
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                    Attempt::load_sqlx(&mut *tx, &id)
                        .await?
                        .ok_or_else(invalid_sqlx)
                })
                .await
                .map_err(|_| failed(false))?;
            run(host, owners, attempt, None, Some((sink, tx)), stop).await
        })
    })
}
pub(super) async fn run(
    host: Harnesses,
    owners: Owners,
    a: Attempt,
    proof: Option<PiPreOffer>,
    forward: Option<(Submitted, mpsc::Sender<RunEvent>)>,
    stop: watch::Receiver<bool>,
) -> Result<RunCompletion, RunFailure> {
    if !a.pins(host.root(), owners, a.successor, stop.clone()).await {
        return Err(failed(false));
    }
    let t = Task {
        root: host.root(),
        owners,
        a: a.clone(),
    };
    let (row, root, stopped) = (a.clone(), host.root(), stop.clone());
    let cwd = {
        let row = row.clone();
        let root = root.clone();
        let stopped = stopped.clone();
        tokio::task::spawn_blocking(move || {
            if !row.path_ok(&root) || stopping(&stopped) {
                return Err(());
            }
            if let Some(raw) = &row.witness
                && row.successor
            {
                let proof: PiPreOffer = serde_json::from_str(raw).map_err(|_| ())?;
                proof
                    .validate_role(
                        &root,
                        row.selection.configuration.model.as_deref(),
                        "assessment",
                    )
                    .map_err(|_| ())?;
            }
            Ok(row.cwd(&root))
        })
        .await
        .map_err(|_| failed(false))?
        .map_err(|_| failed(false))?
    };
    let assignment = db::write_sqlite(&db_path(&root), db::Policy::Delivery, async move |tx| {
        let fresh = Attempt::load_sqlx(&mut *tx, &row.target)
            .await?
            .ok_or_else(invalid_sqlx)?;
        let a = fresh
            .assignment_sqlx(&mut *tx, &owners, row.successor)
            .await?
            .ok_or_else(invalid_sqlx)?;
        if fresh.state != "reserved"
            || fresh.physical != row.physical
            || fresh.seal != row.seal
            || stopping(&stopped)
            || sqlx::query(
                "UPDATE assessment_attempts SET state='running' WHERE id=? AND state='reserved'",
            )
            .bind(&row.physical)
            .execute(&mut *tx)
            .await?
            .rows_affected()
                != 1
        {
            return Err(invalid_sqlx());
        }
        Ok(a)
    })
    .await
    .map_err(|_| failed(false))?;
    let req = RunRequest {
        purpose: if a.kind == "merge" {
            RunPurpose::Proposal
        } else {
            RunPurpose::Specify
        },
        data_dir: host.root(),
        cwd,
        attempt_id: a.physical.clone(),
        selection: assignment.selection.clone(),
        instructions: assignment.instructions,
        prompt: assignment.prompt,
        history: vec![],
    };
    let state = ContinuityState::default();
    let pos = SessionPosition {
        role: "assessment".into(),
        conversation_id: a.target.clone(),
        authority_revision: a.seal.clone(),
        instructions_revision: digest(req.instructions.as_bytes()),
        context_revision: digest(req.prompt.as_bytes()),
        covered_exchange: a.physical.clone(),
    };
    let d = continuity::delivery(
        None,
        &pos,
        &state,
        req.selection.configuration.agent_id != "mistral-vibe",
    );
    let plan = NativePlan {
        owner_saves_view: true,
        delivery: Some(d),
        required_onboarding_identity: proof,
        ..Default::default()
    };
    let result = Submitted::default();
    let desc = (owners.get(&a.kind).map_err(|_| failed(false))?.submission)(result.clone());
    let port = super::direct(
        &host,
        &req,
        a.target.clone(),
        desc,
        Some((t.clone(), plan.clone())),
    );
    let (tx, mut rx) = mpsc::channel(16);
    let sender = forward.as_ref().map(|(_, tx)| tx.clone());
    let (event_root, event_op) = (host.root(), a.physical.clone());
    let pump = async move {
        let mut total = 0usize;
        while let Some(RunEvent::TextDelta(chunk)) = rx.recv().await {
            total = total.checked_add(chunk.len()).ok_or(())?;
            if total > 32 * 1024 {
                return Err(());
            }
            let mut db = db::connect_sqlite(&db_path(&event_root), db::Policy::Delivery)
                .await
                .map_err(|_| ())?;
            let changed = sqlx::query(
                "UPDATE assessment_attempts SET partial=partial || ? WHERE id=? AND state='running'
                AND length(CAST(partial AS BLOB))+length(CAST(? AS BLOB))<=32768",
            )
            .bind(&chunk)
            .bind(&event_op)
            .bind(&chunk)
            .execute(&mut db)
            .await
            .map_err(|_| ())?
            .rows_affected();
            if changed != 1 {
                return Err(());
            }
            if let Some(events) = &sender {
                events
                    .send(RunEvent::TextDelta(chunk))
                    .await
                    .map_err(|_| ())?
            }
        }
        Ok::<_, ()>(())
    };
    let (outcome, drained) = tokio::join!(port(req, tx, stop.clone()), pump);
    let ok = outcome.is_ok() && drained.is_ok();
    let safe = outcome.as_ref().err().is_some_and(|e| {
        e.dispatch == DispatchState::NotDispatched
            && matches!(
                e.code,
                Code::Timeout
                    | Code::Unavailable
                    | Code::ProviderFailed
                    | Code::Protocol
                    | Code::PolicyUnsupported
            )
    }) && drained.is_ok()
        && a.selection.configuration.agent_id == "pi"
        && a.selection.configuration.model.is_some();
    let witness = if safe {
        plan.stopped_before_offer
            .get()
            .and_then(|w| serde_json::to_string(w).ok())
    } else {
        None
    };
    let save = result.get().cloned();
    let value = save.clone();
    let root = host.root();
    let stop2 = stop.clone();
    let pins_ok = a
        .pins(root.clone(), owners, a.successor, stop.clone())
        .await;
    db::write_sqlite(&db_path(&root), db::Policy::Delivery, async move |tx| {
        let candidate: Option<String> = sqlx::query_scalar(
            "SELECT submission FROM assessment_attempts WHERE id=? AND state='running'",
        )
        .bind(&a.physical)
        .fetch_one(&mut *tx)
        .await?;
        let auth = pins_ok
            && a.assignment_sqlx(&mut *tx, &owners, a.successor)
                .await?
                .is_some()
            && !stopping(&stop2);
        let completed = auth
            && ok
            && value
                .as_ref()
                .is_some_and(|v| Some(v.to_string()) == candidate);
        let state_name = if stopping(&stop2) {
            "cancelled"
        } else if completed {
            "completed"
        } else if auth
            && witness.is_some()
            && candidate.is_none()
            && no_effects_sqlx(&mut *tx, &a.physical).await?
        {
            "interrupted"
        } else {
            "unknown"
        };
        if completed && a.successor {
            let value = value.as_ref().ok_or_else(invalid_sqlx)?;
            sqlx::query("INSERT INTO assessment_advisories(parent,attempt,result) VALUES(?,?,?)")
                .bind(&a.parent)
                .bind(&a.physical)
                .bind(value.to_string())
                .execute(&mut *tx)
                .await?;
            let owner = owners.get(&a.kind)?;
            (owner.publish)(&mut *tx, &a.parent, value).await?;
        }
        let cp = completed
            .then(|| plan.completed.get())
            .flatten()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| invalid_sqlx())?;
        let next = continuity::accepted_state(&state, &plan, d);
        if sqlx::query(
            "UPDATE assessment_attempts SET state=?,witness=?,checkpoint=?,position=?,continuity=?
             WHERE id=? AND state='running' AND EXISTS(SELECT 1 FROM assessment_sessions WHERE id=? AND active=?)",
        )
        .bind(state_name)
        .bind(if state_name == "interrupted" {
            witness
        } else {
            None
        })
        .bind(cp)
        .bind(completed.then(|| json!(pos).to_string()))
        .bind(completed.then(|| json!(next).to_string()))
        .bind(&a.physical)
        .bind(&a.target)
        .bind(&a.physical)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            != 1
        {
            return Err(invalid_sqlx());
        }
        Ok(completed)
    })
    .await
    .map_err(|_| failed(true))?
    .then_some(())
    .ok_or_else(|| {
        outcome
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_else(|| failed(true))
    })?;
    if let (Some((sink, _)), Some(v)) = (forward, save) {
        sink.set(v).map_err(|_| failed(true))?
    }
    outcome
}
const NO_EFFECTS: &str =
    "SELECT EXISTS(SELECT 1 FROM assessment_attempts WHERE id=?1 AND partial='' AND submission IS NULL)
        AND NOT EXISTS(SELECT 1 FROM codemode_runs WHERE turn_id=?1 AND scope='specify')
        AND NOT EXISTS(SELECT 1 FROM conversation_tool_calls WHERE turn_id=?1 AND scope='specify')
        AND NOT EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE turn_id=?1 AND scope='specify')";

pub(super) async fn no_effects_sqlx(db: &mut SqliteConnection, op: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(NO_EFFECTS).bind(op).fetch_one(db).await
}
