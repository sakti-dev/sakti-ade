//! A logical child has one owning parent call. A recovered process cannot
//! publish to another parent, mint a nested grant, or manufacture a completion.
use super::*;
use crate::plan::{
    continuity as instructions,
    native::{ContinuityState, SessionPosition},
};
use rusqlite::Result as Db;
use sakti_protocol::{CodemodeWsEvent, SubagentRun, ToolStatus};
use sakti_runtime_contract::{DispatchState, RunErrorCode};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    future::Future,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    pin::Pin,
    sync::{LazyLock, Mutex, Weak},
};

pub(super) struct Live {
    pub(super) host: super::super::Harnesses,
    pub(super) supervisor: Supervisor,
    pub(super) id: String,
    pub(super) parent_scope: Scope,
    pub(super) parent: String,
    pub(super) selection: AgentSelection,
    pub(super) args: Value,
    pub(super) policy: Arc<PathPolicy>,
    pub(super) parent_policy: Arc<PathPolicy>,
    pub(super) owner: Option<Arc<dyn DomainDispatcher>>,
    pub(super) ordinal: Option<u32>,
    pub(super) conversation: String,
    pub(super) cancel: watch::Receiver<bool>,
    pub(super) dropped: watch::Receiver<bool>,
    pub(super) wake: mpsc::Sender<(String, PiPreOffer)>,
    pub(super) bind: SessionBinder,
    pub(super) started: u64,
    pub(super) deadline: Instant,
}
type Slots = HashMap<(PathBuf, String), Weak<Live>>;
static LIVE: LazyLock<Mutex<Slots>> = LazyLock::new(Mutex::default);
pub(super) fn existing(root: &Path, id: &str) -> Option<Arc<Live>> {
    LIVE.lock()
        .ok()?
        .get(&(root.to_owned(), id.to_owned()))?
        .upgrade()
}
struct Remove((PathBuf, String));
impl Drop for Remove {
    fn drop(&mut self) {
        if let Ok(mut m) = LIVE.lock() {
            m.remove(&self.0);
        }
    }
}

pub(super) fn digest(b: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(b))
}
pub(super) fn invalid() -> Error {
    Error::InvalidQuery
}
pub(super) fn uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|v| {
        v.get_version_num() == 4 && v.get_variant() == uuid::Variant::RFC4122 && v.to_string() == s
    })
}
// Only this role's durable parent operation can supply authority; no attempt IDs
// or paths from the recovery request are used to compose a provider grant.
pub(super) fn parent_stamp(
    c: &Connection,
    scope: &str,
    parent: &str,
    selection: &str,
) -> Db<Option<String>> {
    let raw:Option<String>=match scope{
        "plan"=>{
            if !crate::plan::codemode::grant_current(c,parent,selection)? {return Ok(None)}
            c.query_row("SELECT json_array(a.logical_id,a.attempt_id,a.registry_revision,a.inputs_revision,
                a.project_ids,a.position) FROM captain_attempts a WHERE a.attempt_id=?",[parent],|r|r.get(0)).optional()?.or_else(||Some(json!(["legacy",parent,selection]).to_string()))
        }
        "onboarding"=>c.query_row("SELECT json_array(m.mission_id,p.project_id,
            json_extract(p.document,'$.attempt'),json_extract(p.document,'$.branch'),json_extract(p.document,'$.base_commit'),
            json_extract(p.document,'$.worktree_identity'),json_extract(p.document,'$.permission_mode'),
            json_extract(p.document,'$.dispatch_binding'),json_extract(p.document,'$.catalog_revision'),
            json_extract(p.document,'$.history[#-1].selection'))
            FROM project_onboarding p JOIN onboarding_missions m USING(project_id)
            WHERE json_extract(p.document,'$.attempt')=? AND json_extract(p.document,'$.state')='running'
            AND coalesce(json_extract(p.document,'$.stop_requested'),0)=0
            AND json_extract(p.document,'$.history[#-1].selection.configuration.agent_id')=json_extract(?2,'$.configuration.agent_id')
            AND json_extract(p.document,'$.history[#-1].selection.configuration.model') IS json_extract(?2,'$.configuration.model')
            AND json_extract(p.document,'$.history[#-1].selection.profile_id') IS json_extract(?2,'$.profile_id')
            AND json_extract(p.document,'$.history[#-1].selection.configuration.options') IS json_extract(?2,'$.configuration.options')",
            (parent,selection),|r|r.get(0)).optional()?,
        "specify"=>c.query_row("SELECT json_array(t.turn_id,t.mission_id,a.conversation_id,t.selection,
            t.revision_at_submit,g.spec_revision,g.approved_revision,g.build_id,s.phase,s.version,s.review_id,
            coalesce(s.resume_required,0),s.blocker,p.mode) FROM specify_turns t JOIN mission_approvals a USING(mission_id)
            LEFT JOIN mission_delivery_gate g USING(mission_id) LEFT JOIN lifecycle_state s ON s.build_id=g.build_id
            LEFT JOIN mission_permission_modes p USING(mission_id)
            WHERE t.turn_id=? AND t.selection=? AND t.state='running' AND t.cancel_requested=0",
            (parent,selection),|r|r.get(0)).optional()?,
        _=>None,
    };
    Ok(raw.map(digest))
}
impl Live {
    pub(super) fn stopped(&self) -> bool {
        *self.cancel.borrow()
            || self.cancel.has_changed().is_err()
            || self.dropped.has_changed().is_err()
            || Instant::now() >= self.deadline
    }
    pub(super) async fn live(&self) -> bool {
        !self.stopped()
            && match &self.owner {
                Some(fence) => fence.current().await,
                None => false,
            }
    }
    async fn stopped_event(&self) {
        let mut cancel = self.cancel.clone();
        let mut drop = self.dropped.clone();
        tokio::select! {_ = cancel.wait_for(|v|*v)=>{},_ = drop.changed()=>{},
        _=tokio::time::sleep_until(self.deadline)=>{}}
    }
    pub(super) fn preset(&self) -> &str {
        self.args["preset"].as_str().unwrap_or("")
    }
    fn prompt(&self) -> String {
        let task = self.args["task"].as_str().unwrap_or("");
        self.args["handoff"].as_str().map_or_else(
            || task.to_owned(),
            |h| format!("{task}\n\nContext from parent:\n{h}"),
        )
    }
    fn title(&self) -> String {
        self.args["title"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.args["task"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(96)
                    .collect()
            })
    }
    pub(super) fn assignment(&self) -> String {
        digest(
            json!([
                self.id,
                self.parent_scope.key(),
                self.parent,
                self.conversation,
                self.ordinal,
                self.args,
                self.selection
            ])
            .to_string(),
        )
    }
    // Physical identity, deny-set and authority fingerprints; raw paths never
    // enter the new persistent state. Only pinned/empty workspace is replayable.
    fn fingerprint(p: &PathPolicy) -> Option<String> {
        let identity = |path: &Path| -> Option<Value> {
            if path.canonicalize().ok()?.as_path() != path {
                return None;
            }
            let m = fs::symlink_metadata(path).ok()?;
            Some(json!([path, m.dev(), m.ino()]))
        };
        let mut mounts = vec![];
        for m in &p.projects {
            let git = m.worktree_root.join(".git");
            let meta = git.symlink_metadata().ok()?;
            let link = if meta.is_file() {
                let f = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&git)
                    .ok()?;
                let actual = f.metadata().ok()?;
                if !actual.is_file()
                    || actual.dev() != meta.dev()
                    || actual.ino() != meta.ino()
                    || actual.len() > 8192
                {
                    return None;
                }
                let mut bytes = Vec::new();
                f.take(8193).read_to_end(&mut bytes).ok()?;
                if bytes.len() > 8192 {
                    return None;
                }
                Some(digest(bytes))
            } else if meta.is_dir() {
                None
            } else {
                return None;
            };
            mounts.push(json!([
                m.project_id,
                m.name,
                identity(&m.worktree_root)?,
                m.pinned_commit,
                meta.dev(),
                meta.ino(),
                link
            ]));
        }
        Some(digest(
            json!([
                format!("{:?}", p.role),
                p.host_data_dir,
                p.home_dir,
                mounts,
                p.other_registered_project_roots,
                p.allowed_external_roots
            ])
            .to_string(),
        ))
    }
    pub(super) fn scope_stamp(&self) -> Option<String> {
        Self::fingerprint(&self.policy)
    }
    fn current_scope(&self) -> Option<String> {
        let current = self.owner.as_ref()?.effective_policy(&self.parent_policy);
        let spec = serde_json::from_value(self.args.clone()).ok()?;
        Self::fingerprint(&child_policy(&current, &spec).ok()?)
    }
    fn mounts(&self) -> Value {
        json!(self.policy.projects.iter().map(|m|json!({
        "project_id":m.project_id,"commit":m.pinned_commit,"root_identity":fs::symlink_metadata(&m.worktree_root)
            .ok().map(|m|[m.dev(),m.ino()])})).collect::<Vec<_>>())
    }
    pub(super) fn pinned(&self) -> bool {
        self.policy
            .allowed_external_roots
            .as_ref()
            .is_some_and(Vec::is_empty)
            && self.policy.projects.iter().all(|p| {
                p.pinned_commit.as_ref().is_some_and(|s| {
                    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
                })
            })
    }
    pub(super) fn pins_available(&self) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        self.pinned()
            && self.policy.projects.iter().all(|m| {
                let Some(pin) = m.pinned_commit.as_deref() else {
                    return false;
                };
                let Ok(mut cmd) = crate::projects::git::command() else {
                    return false;
                };
                std::time::Instant::now() < deadline
                    && crate::projects::git::run(
                        cmd.arg("-C").arg(&m.worktree_root).args([
                            "--no-replace-objects",
                            "cat-file",
                            "-t",
                            pin,
                        ]),
                        &[],
                        64,
                        false,
                        deadline,
                    )
                    .is_ok_and(|v| v == b"commit\n")
            })
    }
    fn publish(&self, status: ToolStatus, reply: String, end: Option<u64>) {
        if !self.conversation.is_empty() {
            self.host.ws_publish(
                super::super::codemode::supervisor::ws_scope(self.parent_scope),
                &self.conversation,
                &self.parent,
                CodemodeWsEvent::SubagentUpdated {
                    ordinal: self.ordinal,
                    run: SubagentRun {
                        id: self.id.clone(),
                        title: self.title(),
                        task: self.prompt(),
                        preset: self.preset().into(),
                        reply,
                        status,
                        started_ms: self.started,
                        ended_ms: end,
                    },
                },
            );
        }
    }
    pub(super) fn db(&self) -> Db<Connection> {
        db::open(self.host.root().join("host.sqlite3"), db::Policy::Delivery)
    }
    pub(super) fn durable(&self, c: &Connection) -> Db<bool> {
        let row=c.query_row("SELECT a.parent_stamp,a.assignment_stamp,a.policy_stamp FROM subagent_assignments a
            JOIN subagent_runs s ON s.id=a.child_id WHERE s.id=?1 AND s.parent_scope=?2 AND s.parent_id=?3
            AND s.parent_ordinal IS ?4 AND s.preset=?5 AND s.arguments=?6 AND s.title=?7 AND s.task=?8
            AND a.parent_conversation=?9 AND a.mounts=?10 AND a.cancelled=0 AND a.selection_json=?11",
            params![self.id,self.parent_scope.key(),self.parent,self.ordinal,self.preset(),self.args.to_string(),self.title(),
                self.prompt(),self.conversation,self.mounts().to_string(),serde_json::to_string(&self.selection).map_err(|_|invalid())?],
            |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
        let Some((parent, assignment, scope)) = row else {
            return Ok(false);
        };
        // A fixture/legacy Plan without a recorded position still runs once
        // under its live fence; it never acquires a recovery witness.
        let selection = serde_json::to_string(&self.selection).map_err(|_| invalid())?;
        let current = parent_stamp(c, self.parent_scope.key(), &self.parent, &selection)?;
        Ok(current.as_deref() == Some(parent.as_str())
            && assignment == self.assignment()
            && self.current_scope().is_some_and(|v| v == scope))
    }
    fn reserve(&self, initial: &str) -> Db<Option<Value>> {
        let c = self.db()?;
        let tx = db::begin_immediate(&c)?;
        if self.stopped() {
            return Err(invalid());
        }
        let scope = self.parent_scope.key();
        let preset = self.preset();
        let args = self.args.to_string();
        let saved: Option<(String, Option<String>, String, Option<u32>)> = tx
            .query_row(
                "SELECT status,result_json,id,parent_ordinal FROM subagent_runs
            WHERE parent_scope=? AND parent_id=? AND preset=? AND arguments=?",
                params![scope, self.parent, preset, args],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((status, result, id, ordinal)) = saved {
            if ordinal != self.ordinal {
                return Err(invalid());
            }
            let selection = serde_json::to_string(&self.selection).map_err(|_| invalid())?;
            let Some(parent) = parent_stamp(&tx, scope, &self.parent, &selection)? else {
                return Err(invalid());
            };
            let scope = self.current_scope().ok_or_else(invalid)?;
            let owns:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM subagent_assignments WHERE child_id=? AND
                selection_json=? AND parent_stamp=? AND policy_stamp=? AND parent_conversation=? AND cancelled=0)",
                params![id,selection,parent,scope,self.conversation],|r|r.get(0))?;
            if status != "completed" || !owns {
                return Err(invalid());
            }
            let value: Value =
                serde_json::from_str(&result.ok_or_else(invalid)?).map_err(|_| invalid())?;
            if value["child_run_id"] != id
                || !value["summary"].is_string()
                || !value["truncated"].is_boolean()
            {
                return Err(invalid());
            }
            return Ok(Some(value));
        }
        let n: usize = tx.query_row(
            "SELECT count(*) FROM subagent_runs WHERE parent_scope=? AND parent_id=?",
            (scope, &self.parent),
            |r| r.get(0),
        )?;
        if n >= MAX_CHILDREN {
            return Err(invalid());
        }
        let selection = serde_json::to_string(&self.selection).map_err(|_| invalid())?;
        let stamp = parent_stamp(&tx, scope, &self.parent, &selection)?.ok_or_else(invalid)?;
        tx.execute("INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,status,started_ms)
            VALUES(?,?,?,?,?,?,?,?,'running',?)",params![self.id,scope,self.parent,self.ordinal,preset,args,self.title(),self.prompt(),self.started])?;
        tx.execute("INSERT INTO subagent_assignments(child_id,current_attempt,parent_conversation,parent_stamp,assignment_stamp,policy_stamp,selection_json,mounts)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![self.id,initial,self.conversation,stamp,self.assignment(),self.scope_stamp().ok_or_else(invalid)?,selection,self.mounts().to_string()])?;
        tx.execute(
            "INSERT INTO subagent_attempts(attempt_id,child_id,state) VALUES(?,?,'admitted')",
            (initial, &self.id),
        )?;
        tx.commit()?;
        Ok(None)
    }
}
// Called by Grant::current. A legacy operation maps only to its matching
// logical run; a superseded physical ID cannot take the legacy branch.
pub(crate) fn grant_current(
    c: &Connection,
    op: &str,
    id: &str,
    selection: &AgentSelection,
) -> Db<bool> {
    let installed: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='subagent_assignments')",
        [],
        |r| r.get(0),
    )?;
    if installed {
        let row:Option<(String,String,String,String,String,bool)>=c.query_row(
            "SELECT s.parent_scope,s.parent_id,a.parent_stamp,a.selection_json,a.current_attempt,
             a.cancelled=0 AND s.status='running' AND x.state='executing' FROM subagent_assignments a
             JOIN subagent_runs s ON s.id=a.child_id JOIN subagent_attempts x ON x.attempt_id=a.current_attempt
             WHERE a.child_id=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).optional()?;
        if let Some((scope, parent, stamp, raw, current, ok)) = row {
            return Ok(ok
                && current == op
                && serde_json::to_string(selection).ok().as_ref() == Some(&raw)
                && parent_stamp(c, &scope, &parent, &raw)?.as_deref() == Some(stamp.as_str()));
        }
    }
    if op != id {
        return Ok(false);
    }
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM subagent_runs WHERE id=? AND status='running')",
        [id],
        |r| r.get(0),
    )
}
struct Fence(Weak<Live>, String);
impl DomainDispatcher for Fence {
    fn names(&self, _: CodemodeRole) -> Vec<String> {
        vec![]
    }
    fn current(&self) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> {
        Box::pin(async {
            let Some(l) = self.0.upgrade() else {
                return false;
            };
            if !l.live().await {
                return false;
            }
            let op = self.1.clone();
            tokio::task::spawn_blocking(move || {
                l.db()
                    .and_then(
                        |c| Ok(l.durable(&c)? && grant_current(&c, &op, &l.id, &l.selection)?),
                    )
                    .unwrap_or(false)
            })
            .await
            .unwrap_or(false)
        })
    }
    fn dispatch<'a>(
        &'a self,
        _: CodemodeRole,
        _: &'a str,
        _: Value,
        _: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(async { Err("No child domain tools".into()) })
    }
}
fn cancel(l: &Live) -> Db<()> {
    let c = l.db()?;
    let tx = db::begin_immediate(&c)?;
    tx.execute(
        "UPDATE subagent_assignments SET cancelled=1 WHERE child_id=? AND EXISTS
        (SELECT 1 FROM subagent_runs WHERE id=?1 AND status!='completed')",
        [&l.id],
    )?;
    tx.execute(
        "UPDATE subagent_attempts SET state='cancelled' WHERE attempt_id=(SELECT current_attempt
        FROM subagent_assignments WHERE child_id=? AND cancelled=1)",
        [&l.id],
    )?;
    tx.execute("UPDATE subagent_runs SET status='interrupted',ended_ms=max(started_ms,?2) WHERE id=?1 AND status!='completed'",
        (&l.id,db::activity::now()))?;
    tx.commit()
}
pub(super) async fn lane<T: Send + 'static>(
    f: impl FnOnce() -> Db<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| "Child storage interrupted")?
        .map_err(|_| "Child storage unavailable".into())
}
enum Finish {
    Complete(Value),
    Park,
    Failed,
}
pub(super) async fn run(
    l: Arc<Live>,
    mut incoming: mpsc::Receiver<(String, PiPreOffer)>,
) -> Result<Value, String> {
    if !l.live().await {
        return Err("Parent stopped".into());
    }
    let mut op = Uuid::new_v4().to_string();
    if let Some(done) = lane({
        let l = l.clone();
        let initial = op.clone();
        move || l.reserve(&initial)
    })
    .await?
    {
        return Ok(done);
    }
    let key = (l.host.root(), l.id.clone());
    LIVE.lock()
        .map_err(|_| "Child owner unavailable")?
        .insert(key.clone(), Arc::downgrade(&l));
    let _remove = Remove(key);
    l.publish(ToolStatus::Running, String::new(), None);
    let mut proof = None;
    loop {
        if !l.live().await {
            break;
        }
        let result = execute(&l, &op, proof.take()).await?;
        match result {
            Finish::Complete(v) => return Ok(v),
            Finish::Failed => return Err("Child failed; no safe replay".into()),
            Finish::Park => {
                tokio::select! {biased; _=l.stopped_event()=>break,
                next=incoming.recv()=>{let Some((n,p))=next else{break};op=n;proof=Some(p);l.publish(ToolStatus::Running,String::new(),None);}}
            }
        }
    }
    lane({
        let l = l.clone();
        move || cancel(&l)
    })
    .await?;
    Err("Parent stopped before child completion".into())
}
async fn execute(l: &Arc<Live>, op: &str, witness: Option<PiPreOffer>) -> Result<Finish, String> {
    let replacement = witness.is_some();
    let cfg = CodemodePortConfig {
        scope: Scope::Subagent,
        conversation_id: l.id.clone(),
        turn_id: op.into(),
        policy: l.policy.clone(),
        registry: Arc::new(CodemodeRegistry::default()),
        domain: Some(Arc::new(Fence(Arc::downgrade(l), op.into()))),
        index: None,
        events: Arc::new(NoopEvents),
        supervisor: l.supervisor.clone(),
    };
    let text = render_turn_instructions(&cfg, "sakti_codemode");
    let pos = SessionPosition {
        role: "subagent".into(),
        conversation_id: l.id.clone(),
        authority_revision: l.scope_stamp().unwrap_or_default(),
        instructions_revision: digest(&text),
        context_revision: l.assignment(),
        covered_exchange: String::new(),
    };
    let prior_state = ContinuityState::default();
    let delivery = instructions::delivery(
        None,
        &pos,
        &prior_state,
        l.selection.configuration.agent_id != "mistral-vibe",
    );
    let native = NativePlan {
        delivery: Some(delivery),
        required_onboarding_identity: witness,
        ..Default::default()
    };
    // One assignment is exactly one exchange. There is never a completed
    // predecessor to seed when safely retrying its still-unoffered first turn.
    let session = matches!(
        l.selection.configuration.agent_id.as_str(),
        "pi" | "codex" | "mistral-vibe"
    )
    .then_some(native.clone());
    let op = op.to_owned();
    let cwd_id = if session.is_some() { &l.id } else { &op };
    let cwd = l.host.root().join(format!("subagent-{cwd_id}"));
    let allowed=lane({let l=l.clone();let op=op.clone();let cwd=cwd.clone();move||{
        if replacement {if !l.pins_available()||super::super::super::roles::private_empty(&cwd).is_err(){return Ok(false)}}
        else if fs::DirBuilder::new().mode(0o700).create(&cwd).is_err(){return Ok(false)}
        let c=l.db()?;let tx=db::begin_immediate(&c)?;
        if l.stopped()||!l.durable(&tx)?{return Ok(false)}
        let ok=tx.execute("UPDATE subagent_attempts SET state='executing' WHERE attempt_id=?1 AND state='admitted'
            AND child_id IN (SELECT a.child_id FROM subagent_assignments a JOIN subagent_runs s ON s.id=a.child_id
            WHERE a.child_id=?2 AND a.current_attempt=?1 AND a.cancelled=0 AND s.status='running')",(&op,&l.id))?==1;
        tx.commit()?;Ok(ok)
    }}).await?;
    if !allowed || !l.live().await {
        lane({
            let l = l.clone();
            move || cancel(&l)
        })
        .await?;
        return Ok(Finish::Failed);
    }
    let port = (l.bind)(&l.host, &op, l.selection.clone(), cfg, session);
    let req = RunRequest {
        attempt_id: op.clone(),
        purpose: RunPurpose::Subagent,
        selection: l.selection.clone(),
        cwd: cwd.clone(),
        data_dir: l.host.root(),
        instructions: text,
        history: vec![],
        prompt: l.prompt(),
    };
    let (tx, mut rx) = mpsc::channel(16);
    let (stop, token) = watch::channel(false);
    let producer = port(req, tx, token);
    let drain = async {
        let mut reply = String::new();
        let mut truncated = false;
        let mut n = 0;
        let mut saved: Option<Instant> = None;
        while let Some(RunEvent::TextDelta(delta)) = rx.recv().await {
            for ch in delta.chars() {
                if n >= MAX_REPLY {
                    truncated = true;
                    break;
                }
                reply.push(ch);
                n += 1;
            }
            if saved.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
                saved = Some(Instant::now());
                let (l, op, part) = (l.clone(), op.clone(), reply.clone());
                let _=lane(move||{
                    let c=l.db()?;let tx=db::begin_immediate(&c)?;
                    if tx.execute("UPDATE subagent_attempts SET reply=?2 WHERE attempt_id=?1 AND state='executing'",
                        (&op,&part))?==1{
                        tx.execute("UPDATE subagent_runs SET reply=?2 WHERE id=?1 AND status='running'
                            AND EXISTS(SELECT 1 FROM subagent_assignments WHERE child_id=?1 AND current_attempt=?3 AND cancelled=0)",
                            (&l.id,&part,&op))?;
                    }
                    tx.commit()
                }).await;
            }
        }
        (reply, truncated)
    };
    let both = async { tokio::join!(producer, drain) };
    tokio::pin!(both);
    let (stopped, (result, (reply, truncated))) = tokio::select! {biased;
    _=l.stopped_event()=>{stop.send_replace(true);(true,both.await)},v=&mut both=>(false,v)};
    let live = !stopped && l.live().await;
    let ok = result.is_ok() && !reply.trim().is_empty();
    let proof = if !replacement
        && l.selection.configuration.model.is_some()
        && l.pinned()
        && reply.is_empty()
        && result.as_ref().is_err_and(|err| {
            err.dispatch == DispatchState::NotDispatched
                && matches!(
                    err.code,
                    RunErrorCode::Unavailable
                        | RunErrorCode::Protocol
                        | RunErrorCode::ProviderFailed
                        | RunErrorCode::Timeout
                        | RunErrorCode::PolicyUnsupported
                )
        }) {
        native.stopped_before_offer.get().cloned()
    } else {
        None
    };
    let blocked = if !reply.is_empty() {
        "Partial output is preserved; acceptance cannot be replayed."
    } else if replacement {
        "The authorized successor did not complete. Inspect its evidence before continuing."
    } else if !l.pinned() {
        "The original child used a mutable checkout or external path; its inputs cannot be frozen."
    } else if result
        .as_ref()
        .is_err_and(|e| e.dispatch == DispatchState::NotDispatched)
    {
        "The selected provider has no verified reaped-before-offer boundary for this assignment."
    } else {
        "The provider may have accepted the prompt or run a tool. Replay is unsafe."
    };
    let ended = db::activity::now().max(l.started);
    let outcome=lane({let l=l.clone();let op=op.clone();let reply=reply.clone();move||{
        let c=l.db()?;let tx=db::begin_immediate(&c)?;
        let live=live && !l.stopped() && l.durable(&tx)? && grant_current(&tx,&op,&l.id,&l.selection)?;
        let proof=proof.filter(|_|live);
        let (state,status)=if !live{("cancelled","interrupted")}else if ok{("completed","completed")}
            else if proof.is_some() && recovery::no_effects(&tx,&op)?{("pre_offer","interrupted")}else{("ambiguous","failed")};
        let value=json!({"summary":reply,"child_run_id":l.id,"truncated":truncated});
        let (cp,position,progress)=if state=="completed" && let Some(cp)=native.completed.get(){
            let state=instructions::next_state(&prior_state,&native.observation.get().cloned().unwrap_or_default(),delivery);
            let position=SessionPosition{covered_exchange:op.clone(),..pos};
            (Some(json!(cp).to_string()),Some(json!(position).to_string()),Some(json!(state).to_string()))
        }else{(None,None,None)};
        if tx.execute("UPDATE subagent_attempts SET state=?2,reply=?3,witness=?4,checkpoint=?5,position=?6,continuity=?7,blocker=?9
            WHERE attempt_id=?1 AND state='executing' AND EXISTS(SELECT 1 FROM subagent_assignments
            WHERE child_id=?8 AND current_attempt=?1 AND cancelled=0)",
            params![op,state,reply,proof.map(|p|json!(p).to_string()),cp,position,progress,l.id,(state=="ambiguous").then_some(blocked)])?!=1{return Err(invalid())}
        if state=="cancelled"{tx.execute("UPDATE subagent_assignments SET cancelled=1 WHERE child_id=?",[&l.id])?;}
        db::activity::finish(&tx,Scope::Subagent,&op)?;
        if tx.execute("UPDATE subagent_runs SET status=?2,reply=?3,result_json=?4,ended_ms=?5
            WHERE id=?1 AND status='running'",params![l.id,status,reply,(state=="completed").then(||value.to_string()),ended])?!=1{return Err(invalid())}
        tx.commit()?;Ok(match state{"completed"=>Finish::Complete(value),"pre_offer"=>Finish::Park,_=>Finish::Failed})
    }}).await?;
    let st = match &outcome {
        Finish::Complete(_) => ToolStatus::Completed,
        Finish::Park => ToolStatus::Interrupted,
        Finish::Failed if !live => ToolStatus::Interrupted,
        _ => ToolStatus::Failed,
    };
    l.publish(st, reply, Some(ended));
    if !matches!(outcome, Finish::Park) {
        let _ = fs::remove_dir(cwd);
    }
    Ok(outcome)
}
