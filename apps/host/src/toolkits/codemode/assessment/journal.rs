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
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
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
    fn seal(&self, kind: &str, parent: &str) -> rusqlite::Result<String> {
        let bytes = serde_json::to_vec(&(
            kind,
            parent,
            &self.mission,
            &self.selection,
            &self.authority,
            &self.instructions,
            &self.prompt,
        ))
        .map_err(|_| invalid())?;
        Ok(digest(&bytes))
    }
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
/// Fingerprint persisted inputs, including changes which preserve human-readable summaries.
pub(crate) fn approved_inputs(db: &Connection, mission: &str) -> rusqlite::Result<Option<String>> {
    let base=db.query_row("SELECT a.proposal_id,a.revision,a.brief_json,b.build_id,b.revision,b.specification,
        r.origin,r.source_turn_id,r.content FROM mission_approvals a JOIN mission_delivery_gate g USING(mission_id)
        JOIN build_authorizations b ON b.mission_id=a.mission_id AND b.build_id=g.build_id
        JOIN specify_approvals p ON p.mission_id=a.mission_id AND p.revision=b.revision
        JOIN specify_revisions r ON r.mission_id=p.mission_id AND r.revision=p.revision
        WHERE a.mission_id=? AND b.revision=g.spec_revision AND b.revision=g.approved_revision AND b.state='ready'",
        [mission],|r| Ok((r.get::<_,String>(3)?,json!([r.get::<_,String>(0)?,r.get::<_,u32>(1)?,r.get::<_,String>(2)?,
            r.get::<_,u32>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,String>(8)?])))).optional()?;
    let Some((build, b)) = base else {
        return Ok(None);
    };
    let members=db.prepare("SELECT m.project_id,m.project_json,p.location,p.base_commit,p.base_branch,p.path,p.directory_id
        FROM mission_members m JOIN build_members p ON p.project_id=m.project_id AND p.build_id=?2
        WHERE m.mission_id=?1 AND p.state='ready' ORDER BY m.ordinal")?.query_map(params![mission,build],|r|
           Ok(json!([r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
               r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?])))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let expected: usize = db.query_row(
        "SELECT COUNT(*) FROM mission_members WHERE mission_id=?",
        [mission],
        |r| r.get(0),
    )?;
    if members.is_empty() || members.len() != expected {
        return Ok(None);
    }
    let refs=db.prepare("SELECT r.ordinal,r.reference_id,r.metadata_json,r.content,r.sha256
        FROM specify_revision_references r JOIN build_authorizations b ON b.mission_id=r.mission_id AND b.revision=r.revision
        WHERE b.build_id=? ORDER BY r.ordinal")?.query_map([&build],|r|{
            let content:String=r.get(3)?; let sha:String=r.get(4)?;
            Ok((r.get::<_,usize>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,sha,digest(content.as_bytes())))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
    if refs.iter().enumerate().any(|(i, r)| i != r.0 || r.3 != r.4) {
        return Ok(None);
    }
    let bytes = serde_json::to_vec(&(build, b, members, refs)).map_err(|_| invalid())?;
    Ok(Some(digest(&bytes)))
}
type ExternalCheck =
    fn(PathBuf, String, bool, watch::Receiver<bool>) -> Pin<Box<dyn Future<Output = bool> + Send>>;
#[derive(Clone, Copy)]
pub(crate) struct Owner {
    pub external: Option<ExternalCheck>,
    pub assignment: fn(&Connection, &str, bool) -> rusqlite::Result<Option<Assignment>>,
    pub submission: fn(Submitted) -> Submission,
    pub publish: fn(&Connection, &str, &Value) -> rusqlite::Result<()>,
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
    pub(super) fn get(&self, kind: &str) -> rusqlite::Result<Owner> {
        match kind {
            "worker" => Ok(self.worker),
            "merge" => Ok(self.merge),
            _ => Err(invalid()),
        }
    }
}
pub(super) fn invalid() -> rusqlite::Error {
    rusqlite::Error::InvalidQuery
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
pub(super) async fn sql<T: Send + 'static>(
    root: PathBuf,
    f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(move || {
        let mut c = db::open(root.join("host.sqlite3"), db::Policy::Delivery)?;
        f(&mut c)
    })
    .await
    .map_err(|_| "Assessment store stopped".to_owned())?
    .map_err(|_| "Assessment store unavailable".into())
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
impl Attempt {
    pub fn load(c: &Connection, target: &str) -> rusqlite::Result<Option<Self>> {
        if !uuid(target) {
            return Ok(None);
        }
        c.query_row(
            "SELECT s.id,s.parent,s.kind,s.mission,s.seal,s.selection,s.cwd_identity,
            a.id,a.state,a.previous IS NOT NULL,a.witness FROM assessment_sessions s
            JOIN assessment_attempts a ON a.id=s.active AND a.session=s.id WHERE s.id=?",
            [target],
            |r| {
                let selection: String = r.get(5)?;
                let parent: String = r.get(1)?;
                let physical: String = r.get(7)?;
                if !uuid(&physical) || !uuid(&parent) {
                    return Err(invalid());
                }
                Ok(Self {
                    target: r.get(0)?,
                    parent,
                    kind: r.get(2)?,
                    mission: r.get(3)?,
                    seal: r.get(4)?,
                    selection: serde_json::from_str(&selection).map_err(|_| invalid())?,
                    directory: r.get(6)?,
                    physical,
                    state: r.get(8)?,
                    successor: r.get(9)?,
                    witness: r.get(10)?,
                })
            },
        )
        .optional()
    }
    pub fn assignment(
        &self,
        c: &Connection,
        owners: &Owners,
        parked: bool,
    ) -> rusqlite::Result<Option<Assignment>> {
        let Some(a) = (owners.get(&self.kind)?.assignment)(c, &self.parent, parked)? else {
            return Ok(None);
        };
        Ok((a.mission == self.mission
            && a.selection == self.selection
            && a.seal(&self.kind, &self.parent)? == self.seal
            && crate::agents::runtime_enabled(c, &self.selection.configuration.agent_id)?)
        .then_some(a))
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
pub(super) fn current(
    c: &Connection,
    owners: &Owners,
    physical: &str,
    target: &str,
    selection: &AgentSelection,
) -> rusqlite::Result<bool> {
    let Some(a) = Attempt::load(c, target)? else {
        return Ok(false);
    };
    Ok(a.physical == physical
        && a.state == "running"
        && a.selection == *selection
        && a.assignment(c, owners, a.successor)?.is_some())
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
        sql(self.root.clone(),move |c| {
            let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if stopping(&stop) || !current(&tx,&t.owners,&t.a.physical,&t.a.target,&t.a.selection)?
                || tx.execute("UPDATE assessment_attempts SET submission=? WHERE id=? AND state='running' AND submission IS NULL",
                   params![args.to_string(),t.a.physical])?!=1 {return Err(invalid())}
            tx.commit()
        }).await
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
            let data = root.clone();
            let stopped = stop.clone();
            let attempt=sql(root,move |c|{
                let kind=match req.purpose{RunPurpose::Proposal=>"merge",RunPurpose::Specify=>"worker",_=>return Err(invalid())};
                let id=Uuid::new_v4().to_string(); let physical=Uuid::new_v4().to_string();
                let base=data.join(if kind=="merge"{"proposal-cwd"}else{"leader-cwd"});
                if base.canonicalize().ok().as_ref()!=Some(&base) {return Err(invalid())}
                let path=base.join(&id);
                std::fs::DirBuilder::new().mode(0o700).create(&path).map_err(|_|invalid())?;
                let directory=directory(&path).ok_or_else(invalid)?;
                let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let a=(owners.get(kind)?.assignment)(&tx,&req.attempt_id,false)?.ok_or_else(invalid)?;
                if stopping(&stopped) || a.mission!=mission || a.selection!=req.selection || a.instructions!=req.instructions || a.prompt!=req.prompt ||
                    !crate::agents::runtime_enabled(&tx,&req.selection.configuration.agent_id)? {return Err(invalid())}
                let seal=a.seal(kind,&req.attempt_id)?;
                tx.execute("INSERT INTO assessment_sessions(id,parent,kind,mission,seal,selection,cwd_identity,active) VALUES(?,?,?,?,?,?,?,?)",
                    params![id,req.attempt_id,kind,mission,seal,serde_json::to_string(&req.selection).map_err(|_|invalid())?,directory,physical])?;
                tx.execute("INSERT INTO assessment_attempts(id,session,state) VALUES(?,?,'reserved')",params![physical,id])?;
                let row=Attempt::load(&tx,&id)?.ok_or_else(invalid)?;
                tx.commit()?; Ok(row)
            }).await.map_err(|_|failed(false))?;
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
    let (assignment, cwd) = sql(root.clone(), move |c| {
        if !row.path_ok(&root) || stopping(&stopped) {
            return Err(invalid());
        }
        if let Some(raw) = &row.witness
            && row.successor
        {
            let proof: PiPreOffer = serde_json::from_str(raw).map_err(|_| invalid())?;
            proof
                .validate_role(
                    &root,
                    row.selection.configuration.model.as_deref(),
                    "assessment",
                )
                .map_err(|_| invalid())?;
        }
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let fresh = Attempt::load(&tx, &row.target)?.ok_or_else(invalid)?;
        let a = fresh
            .assignment(&tx, &owners, row.successor)?
            .ok_or_else(invalid)?;
        if fresh.state != "reserved"
            || fresh.physical != row.physical
            || fresh.seal != row.seal
            || stopping(&stopped)
            || tx.execute(
                "UPDATE assessment_attempts SET state='running' WHERE id=? AND state='reserved'",
                [&row.physical],
            )? != 1
        {
            return Err(invalid());
        }
        tx.commit()?;
        Ok((a, row.cwd(&root)))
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
            let (op, part) = (event_op.clone(), chunk.clone());
            sql(event_root.clone(),move |c|{if c.execute("UPDATE assessment_attempts SET partial=partial || ? WHERE id=? AND state='running'
                AND length(CAST(partial AS BLOB))+length(CAST(? AS BLOB))<=32768",params![part,op,part])?!=1{return Err(invalid())}Ok(())}).await.map_err(|_|())?;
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
    sql(root,move|c|{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let candidate:Option<String>=tx.query_row("SELECT submission FROM assessment_attempts WHERE id=? AND state='running'",[&a.physical],|r|r.get(0))?;
        let auth=pins_ok && a.assignment(&tx,&owners,a.successor)?.is_some() && !stopping(&stop2);
        let completed=auth && ok && value.as_ref().is_some_and(|v|Some(v.to_string())==candidate);
        let state_name=if stopping(&stop2){"cancelled"}else if completed{"completed"}
            else if auth && witness.is_some() && candidate.is_none() && no_effects(&tx,&a.physical)?{"interrupted"}else{"unknown"};
        if completed && a.successor {
            let value=value.as_ref().ok_or_else(invalid)?;
            tx.execute("INSERT INTO assessment_advisories(parent,attempt,result) VALUES(?,?,?)",params![a.parent,a.physical,value.to_string()])?;
            (owners.get(&a.kind)?.publish)(&tx,&a.parent,value)?;
        }
        let cp=completed.then(||plan.completed.get()).flatten().map(serde_json::to_string).transpose().map_err(|_|invalid())?;
        let obs=plan.observation.get().cloned().unwrap_or_default();
        let next=continuity::next_state(&state,&obs,d);
        if tx.execute("UPDATE assessment_attempts SET state=?,witness=?,checkpoint=?,position=?,continuity=?
            WHERE id=? AND state='running' AND EXISTS(SELECT 1 FROM assessment_sessions WHERE id=? AND active=?)",
            params![state_name,if state_name=="interrupted"{witness}else{None},cp,completed.then(||json!(pos).to_string()),completed.then(||json!(next).to_string()),a.physical,a.target,a.physical])?!=1{return Err(invalid())}
        tx.commit()?;Ok(completed)
    }).await.map_err(|_|failed(true))?.then_some(()).ok_or_else(||outcome.as_ref().err().cloned().unwrap_or_else(||failed(true)))?;
    if let (Some((sink, _)), Some(v)) = (forward, save) {
        sink.set(v).map_err(|_| failed(true))?
    }
    outcome
}
pub(super) fn no_effects(c: &Connection, op: &str) -> rusqlite::Result<bool> {
    c.query_row("SELECT EXISTS(SELECT 1 FROM assessment_attempts WHERE id=?1 AND partial='' AND submission IS NULL)
        AND NOT EXISTS(SELECT 1 FROM codemode_runs WHERE turn_id=?1 AND scope='specify')
        AND NOT EXISTS(SELECT 1 FROM conversation_tool_calls WHERE turn_id=?1 AND scope='specify')
        AND NOT EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE turn_id=?1 AND scope='specify')",[op],|r|r.get(0))
}
