//! A logical child has one owning parent call. A recovered process cannot
//! publish to another parent, mint a nested grant, or manufacture a completion.
use super::*;
use crate::plan::{
    continuity as instructions,
    native::{ContinuityState, SessionPosition},
};
use reylo::sqlx::{self, SqliteConnection};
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
    pub(super) parent_selection: AgentSelection,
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
pub(super) fn uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|v| {
        v.get_version_num() == 4 && v.get_variant() == uuid::Variant::RFC4122 && v.to_string() == s
    })
}
pub(super) fn invalid_sqlx() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid subagent state".into())
}
fn int_encode(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}
const PLAN_LEGACY_GRANT: &str =
    "SELECT EXISTS(SELECT 1 FROM plan_turns JOIN plan_answer_selections USING(request_id)
        WHERE request_id=? AND status='running' AND selection_json=?)";
async fn plan_registry_revision_sqlx(
    db: &mut SqliteConnection,
    logical: &str,
) -> sqlx::Result<String> {
    let rows: Vec<(String, String, String, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT p.project_id,p.name,p.root_path,p.common_dir,
          x.commit_id, (x.project_id IS NOT NULL OR NOT EXISTS(SELECT 1 FROM explorations WHERE request_id=?1))
          FROM projects p LEFT JOIN exploration_projects x ON x.project_id=p.project_id
          AND x.exploration_id=(SELECT exploration_id FROM explorations WHERE request_id=?1) ORDER BY p.project_id LIMIT 129",
    )
    .bind(logical)
    .fetch_all(&mut *db)
    .await?;
    let kind: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM explorations WHERE request_id=?)")
            .bind(logical)
            .fetch_one(db)
            .await?;
    tokio::task::spawn_blocking(move || {
        let mut stamp = Vec::new();
        for (index, (project_id, name, root_path, common, pin, active)) in
            rows.into_iter().enumerate()
        {
            if index >= 128 {
                return Err(invalid_sqlx());
            }
            let fsid = |s: &str| -> sqlx::Result<(u64, u64)> {
                let path = Path::new(s);
                if path.canonicalize().ok().as_deref() != Some(path) {
                    return Err(invalid_sqlx());
                }
                let m = fs::symlink_metadata(path).map_err(|_| invalid_sqlx())?;
                if !m.is_dir() {
                    return Err(invalid_sqlx());
                }
                Ok((m.dev(), m.ino()))
            };
            let entry = if active {
                let p = sakti_protocol::Project {
                    project_id,
                    name,
                    root_path,
                };
                let dotgit = Path::new(&p.root_path).join(".git");
                let m = fs::symlink_metadata(&dotgit).map_err(|_| invalid_sqlx())?;
                let link = if m.is_file() && m.len() <= 8192 {
                    let f = fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                        .open(&dotgit)
                        .map_err(|_| invalid_sqlx())?;
                    if !f
                        .metadata()
                        .is_ok_and(|s| s.is_file() && s.ino() == m.ino() && s.dev() == m.dev())
                    {
                        return Err(invalid_sqlx());
                    }
                    let mut bytes = Vec::new();
                    f.take(8193)
                        .read_to_end(&mut bytes)
                        .map_err(|_| invalid_sqlx())?;
                    if bytes.len() > 8192 {
                        return Err(invalid_sqlx());
                    }
                    Some(digest(&bytes))
                } else if m.is_dir() {
                    None
                } else {
                    return Err(invalid_sqlx());
                };
                json!([
                    p,
                    common,
                    fsid(&p.root_path)?,
                    fsid(&common)?,
                    [m.dev(), m.ino(), link],
                    pin
                ])
            } else {
                json!(["excluded", project_id, root_path])
            };
            stamp.push(entry);
        }
        let encoded = serde_json::to_string(&(
            "captain-mounts-v1",
            kind,
            std::env::var_os("HOME").map(|h| digest(h.as_encoded_bytes())),
            stamp,
        ))
        .map_err(|_| invalid_sqlx())?;
        Ok(digest(encoded.as_bytes()))
    })
    .await
    .map_err(|_| invalid_sqlx())?
}
async fn plan_grant_current_sqlx(
    db: &mut SqliteConnection,
    operation: &str,
    selection: &str,
    background: bool,
) -> sqlx::Result<bool> {
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='captain_attempts')",
    )
    .fetch_one(&mut *db)
    .await?;
    if !installed {
        if background {
            return Ok(false);
        }
        return sqlx::query_scalar(PLAN_LEGACY_GRANT)
            .bind(operation)
            .bind(selection)
            .fetch_one(db)
            .await;
    }
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT a.logical_id,a.registry_revision FROM captain_attempts a
         JOIN plan_turns t ON t.request_id=a.logical_id JOIN plan_answer_selections s USING(request_id)
         WHERE a.attempt_id=?1 AND s.selection_json=?2
           AND (t.status='running' OR (?3 AND t.status='completed'))",
    )
    .bind(operation)
    .bind(selection)
    .bind(background)
    .fetch_optional(&mut *db)
    .await?;
    match row {
        Some((id, Some(revision))) => Ok(plan_registry_revision_sqlx(db, &id).await? == revision),
        Some((_id, None)) => Ok(false),
        None if background => Ok(false),
        None => {
            // Only legacy fixture/legacy rows, never a superseded physical attempt.
            let owns: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM captain_attempts WHERE logical_id=?)",
            )
            .bind(operation)
            .fetch_one(&mut *db)
            .await?;
            if owns {
                return Ok(false);
            }
            sqlx::query_scalar(PLAN_LEGACY_GRANT)
                .bind(operation)
                .bind(selection)
                .fetch_one(db)
                .await
        }
    }
}
const PARENT_STAMP_PLAN: &str =
    "SELECT json_array(a.logical_id,a.attempt_id,a.registry_revision,a.inputs_revision,
                a.project_ids,CASE WHEN ?2 THEN NULL ELSE a.position END)
     FROM captain_attempts a WHERE a.attempt_id=?1";
const PARENT_STAMP_ONBOARDING: &str = "SELECT json_array(m.mission_id,p.project_id,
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
            AND json_extract(p.document,'$.history[#-1].selection.configuration.options') IS json_extract(?2,'$.configuration.options')";
const PARENT_STAMP_SPECIFY: &str = "SELECT json_array(t.turn_id,t.mission_id,a.conversation_id,t.selection,
            t.revision_at_submit,g.spec_revision,g.approved_revision,g.build_id,s.phase,s.version,s.review_id,
            coalesce(s.resume_required,0),s.blocker,p.mode) FROM specify_turns t JOIN mission_approvals a USING(mission_id)
            LEFT JOIN mission_delivery_gate g USING(mission_id) LEFT JOIN lifecycle_state s ON s.build_id=g.build_id
            LEFT JOIN mission_permission_modes p USING(mission_id)
            WHERE t.turn_id=?1 AND t.selection=?2 AND t.cancel_requested=0
              AND (t.state='running' OR (?3 AND t.state='completed'))";
// Only this role's durable parent operation can supply authority; no attempt IDs
// or paths from the recovery request are used to compose a provider grant.
pub(super) async fn assignment_parent_stamp_sqlx(
    db: &mut SqliteConnection,
    scope: &str,
    parent: &str,
    selection: &str,
    background: bool,
    admitting: bool,
) -> sqlx::Result<Option<String>> {
    let completed_allowed = background && !admitting;
    let raw: Option<String> = match scope {
        "plan" => {
            if !plan_grant_current_sqlx(&mut *db, parent, selection, completed_allowed).await? {
                return Ok(None);
            }
            // The final checkpoint advances the Captain's position at normal
            // settlement. Background authority is bound to the originating
            // attempt and registry instead of that mutable provider position.
            sqlx::query_scalar(PARENT_STAMP_PLAN)
                .bind(parent)
                .bind(background)
                .fetch_optional(db)
                .await?
                .or_else(|| (!background).then(|| json!(["legacy", parent, selection]).to_string()))
        }
        "onboarding" if !background => {
            sqlx::query_scalar(PARENT_STAMP_ONBOARDING)
                .bind(parent)
                .bind(selection)
                .fetch_optional(db)
                .await?
        }
        "specify" => {
            sqlx::query_scalar(PARENT_STAMP_SPECIFY)
                .bind(parent)
                .bind(selection)
                .bind(completed_allowed)
                .fetch_optional(db)
                .await?
        }
        _ => None,
    };
    Ok(raw.map(digest))
}
pub(super) enum Admission {
    Start,
    Replay(Value),
    ProviderDisabled,
}

impl Live {
    fn background(&self) -> bool {
        self.args["background"] == true
    }

    pub(super) fn stopped(&self) -> bool {
        *self.cancel.borrow()
            || self.cancel.has_changed().is_err()
            || self.dropped.has_changed().is_err()
    }
    pub(super) async fn live(&self) -> bool {
        if self.stopped() {
            return false;
        }
        if self.background() {
            let Ok(mut db) = db::connect_sqlite(&self.db_path(), db::Policy::Observation).await
            else {
                return false;
            };
            return self.durable_sqlx(&mut db).await.unwrap_or(false)
                && crate::agents::plan_runtime_enabled(
                    &mut db,
                    &self.selection.configuration.agent_id,
                )
                .await
                .unwrap_or(false);
        }
        self.parent_live().await
    }

    async fn parent_live(&self) -> bool {
        match &self.owner {
            Some(fence) => fence.current().await,
            None => false,
        }
    }
    async fn stopped_event(&self) {
        let mut cancel = self.cancel.clone();
        let mut drop = self.dropped.clone();
        tokio::select! {
            _ = cancel.wait_for(|v| *v) => {},
            _ = drop.changed() => {},
            _ = async {
                if !self.background() {
                    std::future::pending::<()>().await;
                }
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    if !self.live().await {
                        break;
                    }
                }
            } => {},
        }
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
    fn stored_args(&self) -> Value {
        let mut args = self.args.clone();
        if self.parent_selection != self.selection {
            args["parent_selection_snapshot"] = json!(self.parent_selection);
        }
        args
    }

    pub(super) fn assignment(&self) -> String {
        digest(
            json!([
                self.id,
                self.parent_scope.key(),
                self.parent,
                self.conversation,
                self.ordinal,
                self.stored_args(),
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
                        provider: Some(self.selection.configuration.agent_id.clone()),
                        model: self.selection.configuration.model.clone(),
                        reply,
                        status,
                        started_ms: self.started,
                        ended_ms: end,
                    },
                },
            );
        }
    }
    pub(super) fn db_path(&self) -> PathBuf {
        self.host.root().join("host.sqlite3")
    }
    pub(super) async fn durable_sqlx(&self, db: &mut SqliteConnection) -> sqlx::Result<bool> {
        let selection = serde_json::to_string(&self.selection).map_err(|_| invalid_sqlx())?;
        let row: Option<(String, String, String)> = sqlx::query_as(
            "SELECT a.parent_stamp,a.assignment_stamp,a.policy_stamp FROM subagent_assignments a
             JOIN subagent_runs s ON s.id=a.child_id WHERE s.id=?1 AND s.parent_scope=?2 AND s.parent_id=?3
             AND s.parent_ordinal IS ?4 AND s.preset=?5 AND s.arguments=?6 AND s.title=?7 AND s.task=?8
             AND a.parent_conversation=?9 AND a.mounts=?10 AND a.cancelled=0 AND a.selection_json=?11",
        )
        .bind(&self.id)
        .bind(self.parent_scope.key())
        .bind(&self.parent)
        .bind(self.ordinal.map(i64::from))
        .bind(self.preset())
        .bind(self.stored_args().to_string())
        .bind(self.title())
        .bind(self.prompt())
        .bind(&self.conversation)
        .bind(self.mounts().to_string())
        .bind(&selection)
        .fetch_optional(&mut *db)
        .await?;
        let Some((parent, assignment, scope)) = row else {
            return Ok(false);
        };
        // A fixture/legacy Plan without a recorded position still runs once
        // under its live fence; it never acquires a recovery witness.
        let parent_selection =
            serde_json::to_string(&self.parent_selection).map_err(|_| invalid_sqlx())?;
        let current = assignment_parent_stamp_sqlx(
            db,
            self.parent_scope.key(),
            &self.parent,
            &parent_selection,
            self.background(),
            false,
        )
        .await?;
        Ok(current.as_deref() == Some(parent.as_str())
            && assignment == self.assignment()
            && self.current_scope().is_some_and(|v| v == scope))
    }
    async fn reserve_sqlx(&self, initial: &str) -> sqlx::Result<Admission> {
        let scope = self.parent_scope.key();
        let preset = self.preset();
        let args = self.stored_args().to_string();
        let title = self.title();
        let prompt = self.prompt();
        let mounts = self.mounts().to_string();
        let assignment = self.assignment();
        let started = int_encode(self.started)?;
        let selection = serde_json::to_string(&self.selection).map_err(|_| invalid_sqlx())?;
        let parent_selection =
            serde_json::to_string(&self.parent_selection).map_err(|_| invalid_sqlx())?;
        let ordinal = self.ordinal.map(i64::from);
        db::write_sqlite(&self.db_path(), db::Policy::Delivery, async |tx| {
            if self.stopped() {
                return Err(invalid_sqlx());
            }
            let saved: Option<(String, Option<String>, String, Option<i64>)> = sqlx::query_as(
                "SELECT status,result_json,id,parent_ordinal FROM subagent_runs
                 WHERE parent_scope=? AND parent_id=? AND preset=? AND arguments=?",
            )
            .bind(scope)
            .bind(&self.parent)
            .bind(preset)
            .bind(&args)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((status, result, id, saved_ordinal)) = saved {
                if saved_ordinal != ordinal && !self.background() {
                    return Err(invalid_sqlx());
                }
                let Some(parent) = assignment_parent_stamp_sqlx(
                    &mut *tx, scope, &self.parent, &parent_selection, self.background(), true,
                ).await?
                else {
                    return Err(invalid_sqlx());
                };
                let scope_stamp = self.current_scope().ok_or_else(invalid_sqlx)?;
                let owns: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM subagent_assignments WHERE child_id=? AND
                     selection_json=? AND parent_stamp=? AND policy_stamp=? AND parent_conversation=? AND cancelled=0)",
                )
                .bind(&id)
                .bind(&selection)
                .bind(&parent)
                .bind(&scope_stamp)
                .bind(&self.conversation)
                .fetch_one(&mut *tx)
                .await?;
                if !owns {
                    return Err(invalid_sqlx());
                }
                if self.background() {
                    return Ok(Admission::Replay(background_receipt(&id, &status)));
                }
                if status != "completed" {
                    return Err(invalid_sqlx());
                }
                let mut value: Value = serde_json::from_str(&result.ok_or_else(invalid_sqlx)?)
                    .map_err(|_| invalid_sqlx())?;
                if value["child_run_id"] != id
                    || !value["summary"].is_string()
                    || !value["truncated"].is_boolean()
                {
                    return Err(invalid_sqlx());
                }
                // A receipt stored before the logical worker identity was carried
                // still names the same run; replay keeps one stable shape.
                if value.get("worker_id").is_none() {
                    value["worker_id"] = json!(id);
                }
                return Ok(Admission::Replay(value));
            }
            if !crate::agents::plan_runtime_enabled(&mut *tx, &self.selection.configuration.agent_id).await? {
                return Ok(Admission::ProviderDisabled);
            }
            let n: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM subagent_runs WHERE parent_scope=? AND parent_id=?",
            )
            .bind(scope)
            .bind(&self.parent)
            .fetch_one(&mut *tx)
            .await?;
            if n >= MAX_CHILDREN as i64 {
                return Err(invalid_sqlx());
            }
            if self.background() {
                let open: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM subagent_runs s JOIN subagent_assignments a ON a.child_id=s.id
                     WHERE s.parent_scope=?1 AND a.parent_conversation=?2 AND s.status='running'
                       AND a.cancelled=0 AND json_extract(s.arguments,'$.background')=1",
                )
                .bind(scope)
                .bind(&self.conversation)
                .fetch_one(&mut *tx)
                .await?;
                if open >= MAX_CHILDREN as i64 {
                    return Err(invalid_sqlx());
                }
            }
            let stamp = assignment_parent_stamp_sqlx(
                &mut *tx, scope, &self.parent, &parent_selection, self.background(), true,
            )
                .await?
                .ok_or_else(invalid_sqlx)?;
            let policy_stamp = self.scope_stamp().ok_or_else(invalid_sqlx)?;
            sqlx::query(
                "INSERT INTO subagent_runs(id,parent_scope,parent_id,parent_ordinal,preset,arguments,title,task,status,started_ms)
                 VALUES(?,?,?,?,?,?,?,?,'running',?)",
            )
            .bind(&self.id)
            .bind(scope)
            .bind(&self.parent)
            .bind(ordinal)
            .bind(preset)
            .bind(&args)
            .bind(&title)
            .bind(&prompt)
            .bind(started)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO subagent_assignments(child_id,current_attempt,parent_conversation,parent_stamp,assignment_stamp,policy_stamp,selection_json,mounts)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            )
            .bind(&self.id)
            .bind(initial)
            .bind(&self.conversation)
            .bind(&stamp)
            .bind(&assignment)
            .bind(&policy_stamp)
            .bind(&selection)
            .bind(&mounts)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO subagent_attempts(attempt_id,child_id,state) VALUES(?,?,'admitted')",
            )
            .bind(initial)
            .bind(&self.id)
            .execute(tx)
            .await?;
            Ok(Admission::Start)
        })
        .await
    }
}
const GRANT_INSTALLED: &str =
    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='subagent_assignments')";
const GRANT_ASSIGNMENT: &str =
    "SELECT s.parent_scope,s.parent_id,a.parent_stamp,a.selection_json,a.current_attempt,
     coalesce(json_extract(s.arguments,'$.parent_selection_snapshot'),a.selection_json),
     a.cancelled=0 AND s.status='running' AND x.state='executing',
     coalesce(json_extract(s.arguments,'$.background'),0)=1 FROM subagent_assignments a
     JOIN subagent_runs s ON s.id=a.child_id JOIN subagent_attempts x ON x.attempt_id=a.current_attempt
     WHERE a.child_id=?";
const GRANT_LEGACY: &str =
    "SELECT EXISTS(SELECT 1 FROM subagent_runs WHERE id=? AND status='running')";
// Called by Grant::current_sqlx. A legacy operation maps only to its matching
// logical run; a superseded physical ID cannot take the legacy branch.
pub(crate) async fn grant_current_sqlx(
    db: &mut SqliteConnection,
    op: &str,
    id: &str,
    selection: &AgentSelection,
) -> sqlx::Result<bool> {
    let installed: bool = sqlx::query_scalar(GRANT_INSTALLED)
        .fetch_one(&mut *db)
        .await?;
    if installed {
        let row: Option<(String, String, String, String, String, String, bool, bool)> =
            sqlx::query_as(GRANT_ASSIGNMENT)
                .bind(id)
                .fetch_optional(&mut *db)
                .await?;
        if let Some((scope, parent, stamp, raw, current, parent_selection, ok, background)) = row {
            return Ok(ok
                && current == op
                && serde_json::to_string(selection).ok().as_ref() == Some(&raw)
                && assignment_parent_stamp_sqlx(
                    db,
                    &scope,
                    &parent,
                    &parent_selection,
                    background,
                    false,
                )
                .await?
                .as_deref()
                    == Some(stamp.as_str()));
        }
    }
    if op != id {
        return Ok(false);
    }
    sqlx::query_scalar(GRANT_LEGACY)
        .bind(id)
        .fetch_one(db)
        .await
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
            let Ok(mut db) = db::connect_sqlite(&l.db_path(), db::Policy::Delivery).await else {
                return false;
            };
            match l.durable_sqlx(&mut db).await {
                Ok(true) => grant_current_sqlx(&mut db, &op, &l.id, &l.selection)
                    .await
                    .unwrap_or(false),
                _ => false,
            }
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
async fn cancel_sqlx(l: &Live) -> Result<(), String> {
    let now_ms = int_encode(db::activity::now()).map_err(|_| "Child storage unavailable")?;
    db::write_sqlite(&l.db_path(), db::Policy::Delivery, async |tx| {
        sqlx::query(
            "UPDATE subagent_assignments SET cancelled=1 WHERE child_id=? AND EXISTS
             (SELECT 1 FROM subagent_runs WHERE id=?1 AND status!='completed')",
        )
        .bind(&l.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE subagent_attempts SET state='cancelled' WHERE attempt_id=(SELECT current_attempt
             FROM subagent_assignments WHERE child_id=? AND cancelled=1)",
        )
        .bind(&l.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE subagent_runs SET status='interrupted',ended_ms=max(started_ms,?2) WHERE id=?1 AND status!='completed'",
        )
        .bind(&l.id)
        .bind(now_ms)
        .execute(tx)
        .await?;
        Ok(())
    })
    .await
    .map_err(|_| "Child storage unavailable".into())
}
// The adapters bound visible output at 32 KiB. The final report is stored
// separately from the streamed preview, whole, at that same bound.
const MAX_FINAL_REPORT: usize = 32 * 1024;
// One serialized Code Mode tool result, JSON escaping included. The durable
// report is not bounded by this; only the foreground preview is.
const MAX_RECEIPT: usize = 32 * 1024;
fn bounded_report(text: &str) -> (String, bool) {
    if text.len() <= MAX_FINAL_REPORT {
        return (text.to_owned(), false);
    }
    let end = text.floor_char_boundary(MAX_FINAL_REPORT);
    (text[..end].to_owned(), true)
}

/// Build the foreground `subagent.run` receipt. A trusted final report is
/// delivered whole when it fits one tool result; otherwise the summary is a
/// labelled head-and-tail preview that names the pinned `worker.read` call. The
/// parent never receives a silently clipped report.
fn receipt(
    worker: &str,
    attempt: &str,
    provider: &str,
    model: &Option<String>,
    report: &str,
    clipped: bool,
    parent_scope: Scope,
) -> Value {
    let total = report.chars().count();
    let can_read = matches!(parent_scope, Scope::Plan | Scope::Specify);
    let label = if can_read {
        format!(
            "[output preview · {total} chars · read with worker.read({{worker_id:\"{worker}\", attempt_id:\"{attempt}\"}})]"
        )
    } else {
        format!("[output preview · {total} chars · full output in the child conversation]")
    };
    let build = |summary: String, truncated: bool, read: bool| {
        let mut value = json!({"summary": summary, "truncated": truncated,
            "worker_id": worker, "child_run_id": worker, "attempt_id": attempt,
            "provider": provider, "model": model});
        if read && can_read {
            value["report"] = json!({"tool": "worker.read", "worker_id": worker,
                "attempt_id": attempt, "chars": total, "bytes": report.len()});
        }
        value
    };
    let serialized = |value: &Value| serde_json::to_string(value).map_or(usize::MAX, |s| s.len());
    let full = build(report.to_owned(), clipped, false);
    if serialized(&full) <= MAX_RECEIPT {
        return full;
    }
    // The report outgrew one result, so bound only this preview. The durable
    // report keeps every character the adapter delivered under its own limit.
    let preview = |take: usize| {
        if take == 0 {
            return format!("{label}\n\n[…]");
        }
        let head = take * 3 / 5;
        let tail = take - head;
        let first: String = report.chars().take(head).collect();
        let last: String = report.chars().skip(total - tail).collect();
        format!("{label}\n\n{first}\n\n[… {total} chars · middle omitted …]\n\n{last}")
    };
    let mut fitting = 0usize;
    let mut over = total;
    while fitting + 1 < over {
        let mid = (fitting + over) / 2;
        if serialized(&build(preview(mid), true, true)) <= MAX_RECEIPT {
            fitting = mid;
        } else {
            over = mid;
        }
    }
    build(preview(fitting), true, true)
}
enum Finish {
    Complete(Value),
    Park,
    Failed(String),
}
pub(super) fn background_receipt(id: &str, status: &str) -> Value {
    json!({"worker_id":id,"child_run_id":id,"status":status,"background":true})
}

pub(super) async fn admit(l: &Live, op: &str) -> Result<Admission, String> {
    if l.stopped() || !l.parent_live().await {
        return Err("Parent stopped".into());
    }
    l.reserve_sqlx(op)
        .await
        .map_err(|_| "Child storage unavailable".into())
}

pub(super) async fn run(
    l: Arc<Live>,
    incoming: mpsc::Receiver<(String, PiPreOffer)>,
) -> Result<Value, String> {
    let op = Uuid::new_v4().to_string();
    match admit(&l, &op).await? {
        Admission::Replay(done) => Ok(done),
        Admission::Start => run_admitted(l, incoming, op).await,
        Admission::ProviderDisabled => Err("provider_disabled".into()),
    }
}

pub(super) async fn run_admitted(
    l: Arc<Live>,
    mut incoming: mpsc::Receiver<(String, PiPreOffer)>,
    mut op: String,
) -> Result<Value, String> {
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
        let result = match execute(&l, &op, proof.take()).await {
            Ok(result) => result,
            Err(error) if l.background() => {
                if cancel_sqlx(&l).await.is_ok() {
                    l.publish(
                        ToolStatus::Interrupted,
                        String::new(),
                        Some(db::activity::now()),
                    );
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        match result {
            Finish::Complete(v) => return Ok(v),
            Finish::Failed(reason) => return Err(reason),
            Finish::Park => {
                tokio::select! {biased; _=l.stopped_event()=>break,
                next=incoming.recv()=>{let Some((n,p))=next else{break};op=n;proof=Some(p);l.publish(ToolStatus::Running,String::new(),None);}}
            }
        }
    }
    cancel_sqlx(&l).await?;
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
        owner_saves_view: true,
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
    let dir_ok = tokio::task::spawn_blocking({
        let l = l.clone();
        let cwd = cwd.clone();
        move || {
            if replacement {
                l.pins_available() && super::super::super::roles::private_empty(&cwd).is_ok()
            } else {
                fs::DirBuilder::new().mode(0o700).create(&cwd).is_ok()
            }
        }
    })
    .await
    .map_err(|_| "Child storage interrupted")?;
    let dispatch = if dir_ok {
        db::write_sqlite(&l.db_path(), db::Policy::Delivery, async |tx| {
            if l.stopped() || !l.durable_sqlx(&mut *tx).await? {
                return Ok(Ok(false));
            }
            if !crate::agents::plan_runtime_enabled(&mut *tx, &l.selection.configuration.agent_id).await? {
                return Ok(Err("provider_disabled"));
            }
            let changed = sqlx::query(
                "UPDATE subagent_attempts SET state='executing' WHERE attempt_id=?1 AND state='admitted'
                 AND child_id IN (SELECT a.child_id FROM subagent_assignments a JOIN subagent_runs s ON s.id=a.child_id
                 WHERE a.child_id=?2 AND a.current_attempt=?1 AND a.cancelled=0 AND s.status='running')",
            )
            .bind(&op)
            .bind(&l.id)
            .execute(tx)
            .await?
            .rows_affected();
            Ok(Ok(changed == 1))
        })
        .await
        .map_err(|_| "Child storage unavailable")?
    } else {
        Ok(false)
    };
    if dispatch != Ok(true) || !l.live().await {
        cancel_sqlx(l).await?;
        l.publish(
            ToolStatus::Interrupted,
            String::new(),
            Some(db::activity::now()),
        );
        let _ = fs::remove_dir(&cwd);
        dispatch?;
        return Ok(Finish::Failed("Child stopped before dispatch".into()));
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
                let _ = db::write_sqlite(&l.db_path(), db::Policy::Delivery, async |tx| {
                    let changed = sqlx::query(
                        "UPDATE subagent_attempts SET reply=?2 WHERE attempt_id=?1 AND state='executing'",
                    )
                    .bind(&op)
                    .bind(&reply)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    if changed == 1 {
                        sqlx::query(
                            "UPDATE subagent_runs SET reply=?2 WHERE id=?1 AND status='running'
                             AND EXISTS(SELECT 1 FROM subagent_assignments WHERE child_id=?1 AND current_attempt=?3 AND cancelled=0)",
                        )
                        .bind(&l.id)
                        .bind(&reply)
                        .bind(&op)
                        .execute(tx)
                        .await?;
                    }
                    Ok(())
                })
                .await;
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
    // Only the provider's own final-message evidence is authoritative. An
    // interrupted turn, a provider failure after partial prose, or an adapter
    // with no provable boundary leaves this empty and the preview stands alone.
    let final_report = native
        .final_message
        .get()
        .filter(|text| !text.trim().is_empty())
        .map(|text| bounded_report(text));
    // The parent reads the complete final report when the provider named one;
    // otherwise the streamed preview is all the Host observed. The preview is
    // never recorded as a final report.
    let (report, clipped) = match &final_report {
        Some((text, clipped)) => (text.as_str(), *clipped),
        None => (reply.as_str(), truncated),
    };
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
    let subscription_inactive = result
        .as_ref()
        .is_err_and(|error| error.code == RunErrorCode::SubscriptionInactive);
    let failure = if subscription_inactive {
        "The selected provider subscription is inactive or expired. Check the subscription or choose another provider and model."
    } else {
        "Child failed; no safe replay"
    };
    let tool_failure = match native.provider_error_detail.get() {
        Some(detail) => format!("{failure} Provider error: {detail}"),
        None => failure.to_owned(),
    };
    let blocked = if subscription_inactive {
        failure
    } else if !reply.is_empty() {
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
    let ended_ms = int_encode(ended).map_err(|_| "Child storage unavailable")?;
    let outcome = db::write_sqlite(&l.db_path(), db::Policy::Delivery, async |tx| {
        let live = live
            && !l.stopped()
            && l.durable_sqlx(&mut *tx).await?
            && grant_current_sqlx(&mut *tx, &op, &l.id, &l.selection).await?;
        let proof = proof.filter(|_| live);
        let (state, status) = if !live {
            ("cancelled", "interrupted")
        } else if ok {
            ("completed", "completed")
        } else if proof.is_some() && recovery::no_effects_sqlx(&mut *tx, &op).await? {
            ("pre_offer", "interrupted")
        } else {
            ("ambiguous", "failed")
        };
        // The foreground receipt stays inside one serialized Code Mode result. A
        // report that outgrows it becomes a labelled preview plus the pinned read.
        let value = receipt(
            &l.id,
            &op,
            &l.selection.configuration.agent_id,
            &l.selection.configuration.model,
            report,
            clipped,
            l.parent_scope,
        );
        // Only trusted evidence is durable; a preview fallback never is.
        let durable = if state == "completed" {
            final_report.as_ref().map(|(text, _)| text.as_str())
        } else {
            None
        };
        let (cp, position, progress) = if state == "completed"
            && let Some(cp) = native.completed.get()
        {
            let state = instructions::accepted_state(&prior_state, &native, delivery);
            let position = SessionPosition {
                covered_exchange: op.clone(),
                ..pos
            };
            (
                Some(json!(cp).to_string()),
                Some(json!(position).to_string()),
                Some(json!(state).to_string()),
            )
        } else {
            (None, None, None)
        };
        let changed = sqlx::query(
            "UPDATE subagent_attempts SET state=?2,reply=?3,witness=?4,checkpoint=?5,position=?6,continuity=?7,blocker=?9,final_report=?10
             WHERE attempt_id=?1 AND state='executing' AND EXISTS(SELECT 1 FROM subagent_assignments
             WHERE child_id=?8 AND current_attempt=?1 AND cancelled=0)",
        )
        .bind(&op)
        .bind(state)
        .bind(&reply)
        .bind(proof.map(|p| json!(p).to_string()))
        .bind(cp)
        .bind(position)
        .bind(progress)
        .bind(&l.id)
        .bind((state == "ambiguous").then_some(blocked))
        // The report is recorded under this exact attempt, independently of the
        // preview above, and only for a turn that settled as a success.
        .bind(durable)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(invalid_sqlx());
        }
        if state == "cancelled" {
            sqlx::query("UPDATE subagent_assignments SET cancelled=1 WHERE child_id=?")
                .bind(&l.id)
                .execute(&mut *tx)
                .await?;
        }
        db::activity::finish_sqlx(&mut *tx, Scope::Subagent, &op).await?;
        let updated = sqlx::query(
            "UPDATE subagent_runs SET status=?2,reply=?3,result_json=?4,ended_ms=?5
             WHERE id=?1 AND status='running'",
        )
        .bind(&l.id)
        .bind(status)
        .bind(durable.unwrap_or(&reply))
        .bind((state == "completed").then(|| value.to_string()))
        .bind(ended_ms)
        .execute(tx)
        .await?
        .rows_affected();
        if updated != 1 {
            return Err(invalid_sqlx());
        }
        Ok(match state {
            "completed" => Finish::Complete(value),
            "pre_offer" => Finish::Park,
            _ => Finish::Failed(tool_failure),
        })
    })
    .await
    .map_err(|_| "Child storage unavailable")?;
    let st = match &outcome {
        Finish::Complete(_) => ToolStatus::Completed,
        Finish::Park => ToolStatus::Interrupted,
        Finish::Failed(_) if !live => ToolStatus::Interrupted,
        _ => ToolStatus::Failed,
    };
    // The child card carries the trusted final report when the provider named one;
    // an unfinished child keeps its streamed preview instead.
    let shown = match (matches!(outcome, Finish::Complete(_)), &final_report) {
        (true, Some((text, _))) => text.clone(),
        _ => reply.clone(),
    };
    l.publish(st, shown, Some(ended));
    if !matches!(outcome, Finish::Park) {
        let _ = fs::remove_dir(cwd);
    }
    Ok(outcome)
}
