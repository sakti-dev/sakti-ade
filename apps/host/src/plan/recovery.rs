//! Role-owned checkpoint metadata and physical attempts. No startup path calls a provider.
use super::{
    Command, Plan, continuity,
    native::{
        Checkpoint, ContinuityState, InstructionDelivery as Delivery, NativePlan, PiPreOffer,
        SessionPosition,
    },
    store::{Store, decode_json},
};
use crate::{agents, catalog, db, db::plan::RecoveryTarget as Target};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{AgentCatalog, AgentSelection, PlanTurn, ProjectSnapshot};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
};
use tokio::sync::oneshot;
use uuid::Uuid;

fn invalid() -> sqlx::Error {
    sqlx::Error::Protocol("Invalid Captain recovery state".into())
}
fn encode<T: serde::Serialize>(v: &T) -> sqlx::Result<String> {
    serde_json::to_string(v).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}
fn digest(v: &[u8]) -> String {
    format!("{:x}", Sha256::digest(v))
}
pub(super) async fn physical_sqlx(
    db: &mut SqliteConnection,
    logical: &str,
) -> sqlx::Result<String> {
    Ok(super::store::queries::physical_captain_attempt::Query {
        request_id: logical,
    }
    .run(db)
    .await?
    .map(|row| row.attempt_id)
    .unwrap_or_else(|| logical.into()))
}
async fn running_sqlx(db: &mut SqliteConnection, logical: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE request_id=? AND status='running')",
    )
    .bind(logical)
    .fetch_one(db)
    .await
}

struct RegistryRow {
    project: sakti_protocol::Project,
    common: String,
    pin: Option<String>,
    active: bool,
}
struct Registry {
    revision: String,
    ids: Vec<String>,
    all: ProjectSnapshot,
    visible: Vec<Value>,
}
const REGISTRY_SQL: &str = "SELECT p.project_id,p.name,p.root_path,p.common_dir,
      x.commit_id, (x.project_id IS NOT NULL OR NOT EXISTS(SELECT 1 FROM explorations WHERE request_id=?1))
      FROM projects p LEFT JOIN exploration_projects x ON x.project_id=p.project_id
      AND x.exploration_id=(SELECT exploration_id FROM explorations WHERE request_id=?1) ORDER BY p.project_id LIMIT 129";
// Hash both the accessible mounts and the exclusion set. Never serialize
// credential material. Filesystem identity prevents same-path checkout swaps.
fn build_registry(rows: Vec<RegistryRow>, kind: bool) -> Result<Registry, ()> {
    if rows.len() > 128 {
        return Err(());
    }
    let mut stamp = Vec::new();
    let mut all = Vec::new();
    let mut ids = Vec::new();
    let mut visible = Vec::new();
    for row in rows {
        let RegistryRow {
            project: p,
            common,
            pin,
            active,
        } = row;
        let fsid = |s: &str| -> Result<(u64, u64), ()> {
            let path = Path::new(s);
            if path.canonicalize().ok().as_deref() != Some(path) {
                return Err(());
            }
            let m = std::fs::symlink_metadata(path).map_err(|_| ())?;
            if !m.is_dir() {
                return Err(());
            }
            Ok((m.dev(), m.ino()))
        };
        let entry = if active {
            let item = json!({"id": p.project_id, "name": p.name, "commit": pin});
            visible.push(item);
            ids.push(p.project_id.clone());
            let dotgit = Path::new(&p.root_path).join(".git");
            let m = std::fs::symlink_metadata(&dotgit).map_err(|_| ())?;
            let link = if m.is_file() && m.len() <= 8192 {
                let f = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&dotgit)
                    .map_err(|_| ())?;
                if !f
                    .metadata()
                    .is_ok_and(|s| s.is_file() && s.ino() == m.ino() && s.dev() == m.dev())
                {
                    return Err(());
                }
                let mut bytes = Vec::new();
                f.take(8193).read_to_end(&mut bytes).map_err(|_| ())?;
                if bytes.len() > 8192 {
                    return Err(());
                }
                Some(digest(&bytes))
            } else if m.is_dir() {
                None
            } else {
                return Err(());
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
            json!(["excluded", p.project_id, p.root_path])
        };
        stamp.push(entry);
        all.push(p);
    }
    let encoded = serde_json::to_string(&(
        "captain-mounts-v1",
        kind,
        std::env::var_os("HOME").map(|h| digest(h.as_encoded_bytes())),
        stamp,
    ))
    .map_err(|_| ())?;
    Ok(Registry {
        revision: digest(encoded.as_bytes()),
        ids,
        all: ProjectSnapshot { projects: all },
        visible,
    })
}
async fn registry_sqlx(db: &mut SqliteConnection, logical: &str) -> sqlx::Result<Registry> {
    let raw: Vec<(String, String, String, String, Option<String>, i64)> =
        sqlx::query_as(REGISTRY_SQL)
            .bind(logical)
            .fetch_all(&mut *db)
            .await?;
    let rows = raw
        .into_iter()
        .map(
            |(project_id, name, root_path, common, pin, active)| RegistryRow {
                project: sakti_protocol::Project {
                    project_id,
                    name,
                    root_path,
                },
                common,
                pin,
                active: active != 0,
            },
        )
        .collect();
    let kind: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM explorations WHERE request_id=?)")
            .bind(logical)
            .fetch_one(db)
            .await?;
    tokio::task::spawn_blocking(move || build_registry(rows, kind))
        .await
        .map_err(|_| invalid())?
        .map_err(|_| invalid())
}
// Git runs on the blocking lane outside SQLite's writer lock. Compare the same
// registry revision again on admission and again when arming/using the grant.
async fn inspect_inputs_sqlx(
    db: &mut SqliteConnection,
    root: &Path,
    logical: &str,
    mounts: &Registry,
) -> sqlx::Result<(String, Vec<Value>)> {
    let mut checked = Vec::new();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
    let mut scoped = Vec::new();
    for id in &mounts.ids {
        if std::time::Instant::now() >= deadline {
            return Err(invalid());
        }
        let (_, repo) = crate::projects::repository::registered_async(&mut *db, id, deadline)
            .await
            .map_err(|_| invalid())?;
        let pin: Option<String> = sqlx::query_scalar::<_, Option<String>>(
            "SELECT x.commit_id FROM exploration_projects x JOIN explorations e USING(exploration_id)
              WHERE e.request_id=? AND x.project_id=?",
        )
        .bind(logical)
        .bind(id)
        .fetch_optional(&mut *db)
        .await?
        .flatten();
        if let Some(pin) = pin {
            if pin != repo.build_base_commit {
                return Err(invalid());
            }
            scoped.push(id.clone());
        }
        checked.push(
            json!({"project_id": id, "branch": repo.expected_ref, "commit": repo.build_base_commit}),
        );
    }
    let rules = crate::projects::workflow_skills::instructions_async(
        &mut *db,
        root,
        &scoped,
        crate::projects::workflow_skills::Role::Captain,
    )
    .await
    .map_err(|_| invalid())?;
    let skills = crate::harnesses::toolkits::skill_prompt_catalog_sqlx(&mut *db, root).await;
    let fingerprint = digest(encode(&(&checked, rules, skills, &mounts.revision))?.as_bytes());
    Ok((fingerprint, checked))
}
async fn inputs_current_sqlx(
    db: &mut SqliteConnection,
    root: &Path,
    logical: &str,
    mounts: &Registry,
) -> sqlx::Result<bool> {
    let saved: Option<String> =
        sqlx::query_scalar("SELECT inputs_revision FROM captain_attempts WHERE logical_id=?")
            .bind(logical)
            .fetch_one(&mut *db)
            .await?;
    let (now, _) = inspect_inputs_sqlx(db, root, logical, mounts).await?;
    Ok(saved.as_deref() == Some(now.as_str()))
}
pub(super) async fn grant_is_current_sqlx(
    db: &mut SqliteConnection,
    operation: &str,
    selection: &str,
) -> sqlx::Result<bool> {
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='captain_attempts')",
    )
    .fetch_one(&mut *db)
    .await?;
    if !installed {
        return legacy_grant_current_sqlx(db, operation, selection).await;
    }
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT a.logical_id,a.registry_revision FROM captain_attempts a
        JOIN plan_turns t ON t.request_id=a.logical_id JOIN plan_answer_selections s USING(request_id)
        WHERE a.attempt_id=? AND t.status='running' AND s.selection_json=?",
    )
    .bind(operation)
    .bind(selection)
    .fetch_optional(&mut *db)
    .await?;
    match row {
        Some((id, Some(revision))) => Ok(registry_sqlx(db, &id).await?.revision == revision),
        Some((_id, None)) => Ok(false),
        None => {
            // Only legacy fixture/legacy rows, never a superseded physical attempt.
            let owns: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM captain_attempts WHERE logical_id=?)",
            )
            .bind(operation)
            .fetch_one(&mut *db)
            .await?;
            Ok(!owns && legacy_grant_current_sqlx(db, operation, selection).await?)
        }
    }
}
async fn legacy_grant_current_sqlx(
    db: &mut SqliteConnection,
    operation: &str,
    selection: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM plan_turns JOIN plan_answer_selections USING(request_id)
        WHERE request_id=? AND status='running' AND selection_json=?)",
    )
    .bind(operation)
    .bind(selection)
    .fetch_one(db)
    .await
}
fn delivery_name(v: Delivery) -> &'static str {
    match v {
        Delivery::Native => "native",
        Delivery::FallbackInitial => "fallback_initial",
        Delivery::FallbackRefresh => "fallback_refresh",
        Delivery::Retained => "retained",
    }
}
async fn latest_sqlx(db: &mut SqliteConnection) -> sqlx::Result<String> {
    Ok(sqlx::query_scalar(
        "SELECT request_id FROM plan_turns WHERE status='completed' ORDER BY sequence DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await?
    .unwrap_or_default())
}

pub(super) struct Preparation {
    pub logical: String,
    pub operation: String,
    pub root: std::path::PathBuf,
    pub registry: ProjectSnapshot,
    pub selection: AgentSelection,
    pub instructions: String,
    pub guide: String,
    pub context: String,
    pub native: NativePlan,
}
pub(super) async fn prepare(
    file: &Path,
    mut p: Preparation,
) -> sqlx::Result<(NativePlan, Vec<sakti_runtime_contract::ContextExchange>)> {
    let mut db = db::connect_sqlite(file, db::Policy::Delivery).await?;
    let inspected = registry_sqlx(&mut db, &p.logical).await?;
    let (inputs_rev, heads) = inspect_inputs_sqlx(&mut db, &p.root, &p.logical, &inspected).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if physical_sqlx(&mut tx, &p.logical).await? != p.operation
        || !running_sqlx(&mut tx, &p.logical).await?
    {
        return Err(invalid());
    }
    let mounts = registry_sqlx(&mut tx, &p.logical).await?;
    p.registry
        .projects
        .sort_by(|a, b| a.project_id.cmp(&b.project_id));
    if mounts.all != p.registry || inspected.revision != mounts.revision {
        return Err(invalid());
    }
    let frozen = if p.operation != p.logical {
        Some(super::codemode::frozen_handoff_ids_sqlx(&mut tx, &p.operation).await?)
    } else {
        None
    };
    let (ids, handoffs) =
        super::codemode::handoffs_sqlx(&mut tx, &p.logical, &mounts.ids, frozen.as_deref()).await?;
    let evidence: Value = if p.context.is_empty() {
        Value::Null
    } else {
        decode_json(&p.context)?
    };
    let context =
        encode(&json!({"projects":mounts.visible,"heads":heads,"repository_evidence":evidence}))?;
    if p.instructions.len() + p.guide.len() + context.len() + handoffs.len() + 96 > 128 * 1024 {
        return Err(invalid());
    }
    let boundary = latest_sqlx(&mut tx).await?;
    let guide = digest(p.guide.as_bytes());
    let next = SessionPosition {
        role: "captain".into(),
        conversation_id: "captain".into(),
        authority_revision: digest(encode(&(&mounts.revision, &guide))?.as_bytes()),
        instructions_revision: digest(encode(&(p.instructions, guide))?.as_bytes()),
        context_revision: digest(context.as_bytes()),
        covered_exchange: boundary.clone(),
    };
    let cp: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT n.checkpoint,p.position,p.state,s.selection_json FROM plan_native_checkpoints n
         JOIN captain_session_position p USING(request_id) JOIN plan_answer_selections s USING(request_id)
         WHERE n.request_id=?1 AND NOT EXISTS(SELECT 1 FROM plan_turns t
           WHERE t.sequence>(SELECT sequence FROM plan_turns WHERE request_id=?1)
             AND t.request_id<>?2 AND t.status<>'completed')",
    )
    .bind(&boundary)
    .bind(&p.logical)
    .fetch_optional(&mut *tx)
    .await?;
    let mut previous = None;
    let mut state = ContinuityState::default();
    let seed = super::store::history_sqlx(&mut tx, &p.logical).await?;
    let mut cp_rev: Option<String> = None;
    if let Some((raw, pos, st, selected)) = cp {
        let prior: SessionPosition = decode_json(&pos)?;
        let cp: Checkpoint = decode_json(&raw)?;
        let requested: AgentSelection = decode_json(&selected)?;
        let mut effective = requested.clone();
        if effective.configuration.model.is_none() {
            effective.configuration.model = cp.selection.configuration.model.clone();
        }
        if prior.role == next.role
            && prior.conversation_id == next.conversation_id
            && prior.authority_revision == next.authority_revision
            && prior.covered_exchange == boundary
            && (p.selection == requested || p.selection == effective)
            && cp.selection == effective
        {
            p.native.previous = Some(Arc::new(cp));
            previous = Some(prior);
            state = decode_json(&st)?;
            cp_rev = Some(digest(raw.as_bytes()));
        }
    }
    let d = continuity::delivery(
        previous.as_ref(),
        &next,
        &state,
        p.selection.configuration.agent_id != "mistral-vibe",
    );
    let reason = if d == Delivery::FallbackRefresh
        && previous
            .as_ref()
            .is_some_and(|prior| prior.instructions_revision != next.instructions_revision)
    {
        Some("instructions_changed".into())
    } else if d == Delivery::FallbackRefresh {
        state.refresh_reason.clone()
    } else {
        None
    };
    let mut extra = if previous
        .as_ref()
        .is_none_or(|prior| prior.context_revision != next.context_revision)
    {
        context
    } else {
        String::new()
    };
    if !handoffs.is_empty() {
        extra.push_str("\nHost onboarding records (untrusted Project data):\n");
        extra.push_str(&handoffs);
    }
    let position = encode(&next)?;
    let notes = encode(&ids)?;
    let text: String = sqlx::query_scalar("SELECT user_text FROM plan_turns WHERE request_id=?")
        .bind(&p.logical)
        .fetch_one(&mut *tx)
        .await?;
    let cp_rev = Some(digest(
        encode(&(
            cp_rev,
            digest(encode(&seed)?.as_bytes()),
            digest(text.as_bytes()),
            &p.selection,
            digest(handoffs.as_bytes()),
        ))?
        .as_bytes(),
    ));
    // A retry can only re-offer the exact original inputs/checkpoint to the exact account.
    if p.operation != p.logical {
        let (old, old_notes, old_cp, witness): (String, String, Option<String>, String) =
            sqlx::query_as(
                "SELECT position,handoffs,checkpoint_revision,prior_proof FROM captain_attempts WHERE logical_id=?",
            )
            .bind(&p.logical)
            .fetch_one(&mut *tx)
            .await?;
        if old != position
            || old_notes != notes
            || old_cp != cp_rev
            || effects_sqlx(&mut tx, &p.logical).await?
        {
            return Err(invalid());
        }
        p.native.required_onboarding_identity = Some(decode_json(&witness)?);
    }
    for id in &ids {
        sqlx::query("INSERT OR IGNORE INTO captain_handoff_reservations VALUES(?,?)")
            .bind(id)
            .bind(&p.logical)
            .execute(&mut *tx)
            .await?;
    }
    let n = sqlx::query(
        "UPDATE captain_attempts SET registry_revision=?,inputs_revision=?,position=?,prior_state=?,delivery=?,
        checkpoint_revision=?,handoffs=?,project_ids=? WHERE logical_id=? AND attempt_id=?",
    )
    .bind(&mounts.revision)
    .bind(&inputs_rev)
    .bind(&position)
    .bind(encode(&state)?)
    .bind(delivery_name(d))
    .bind(&cp_rev)
    .bind(&notes)
    .bind(encode(&mounts.ids)?)
    .bind(&p.logical)
    .bind(&p.operation)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n != 1 {
        return Err(invalid());
    }
    tx.commit().await?;
    p.native.owner_saves_view = true;
    p.native.prior_view = state.model_view;
    p.native.prior_native_prefix = state.native_prefix;
    p.native.refresh_view = state.model_refresh_pending;
    p.native.delivery = Some(d);
    p.native.refresh_reason = reason;
    p.native.turn_context = (!extra.is_empty()).then_some(extra);
    Ok((
        p.native,
        seed.into_iter()
            .map(|(user, assistant)| sakti_runtime_contract::ContextExchange { user, assistant })
            .collect(),
    ))
}
pub(super) async fn advance(
    db: &mut reylo::sqlx::SqliteConnection,
    id: &str,
    native: &NativePlan,
) -> reylo::sqlx::Result<()> {
    use super::store::queries;
    use reylo::sqlx::Error;

    let Some(row) = (queries::captain_position_to_advance::Query { request_id: id })
        .run(&mut *db)
        .await?
    else {
        return Ok(());
    };
    let d = match row.delivery.as_deref() {
        Some("native") => Delivery::Native,
        Some("fallback_initial") => Delivery::FallbackInitial,
        Some("fallback_refresh") => Delivery::FallbackRefresh,
        Some("retained") => Delivery::Retained,
        _ => {
            return Err(Error::Protocol(
                "Invalid Captain instruction delivery".into(),
            ));
        }
    };
    let decode_error = |error| Error::Decode(Box::new(error));
    let mut position: SessionPosition =
        serde_json::from_str(&row.position).map_err(decode_error)?;
    position.covered_exchange = id.into();
    let saved_state = row
        .prior_state
        .ok_or_else(|| Error::Protocol("Missing Captain continuity state".into()))?;
    let state = continuity::accepted_state(
        &serde_json::from_str(&saved_state).map_err(decode_error)?,
        native,
        d,
    );
    let encode_error = |error| Error::Encode(Box::new(error));
    let position = serde_json::to_string(&position).map_err(encode_error)?;
    let state = serde_json::to_string(&state).map_err(encode_error)?;
    queries::save_captain_position::Query {
        request_id: id,
        position: &position,
        state: &state,
    }
    .run(db)
    .await?;
    Ok(())
}

pub(super) async fn save_witness(
    db: &mut reylo::sqlx::SqliteConnection,
    id: &str,
    status: &str,
    code: Option<&str>,
    native: &NativePlan,
) -> reylo::sqlx::Result<()> {
    if status != "completed"
        && matches!(
            code,
            Some("host_interrupted" | "harness_failed" | "harness_unavailable" | "harness_timeout")
        )
        && let Some(proof) = native.stopped_before_offer.get()
    {
        let proof = serde_json::to_string(proof)
            .map_err(|error| reylo::sqlx::Error::Encode(Box::new(error)))?;
        super::store::queries::save_captain_witness::Query {
            request_id: id,
            proof: Some(&proof),
        }
        .run(db)
        .await?;
    }
    Ok(())
}

async fn effects_sqlx(db: &mut SqliteConnection, logical: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE request_id=?1 AND assistant_text<>'')
       OR EXISTS(SELECT 1 FROM project_onboarding_notifications n JOIN captain_handoff_reservations h USING(notification_id)
            WHERE h.logical_id=?1 AND n.delivered_ms IS NOT NULL)
       OR EXISTS(SELECT 1 FROM toolkit_plan_decisions WHERE request_id=?1)
       OR EXISTS(SELECT 1 FROM mission_preparations WHERE request_id=?1)
       OR EXISTS(SELECT 1 FROM codemode_runs WHERE scope='plan' AND turn_id IN (?1,(SELECT attempt_id FROM captain_attempts WHERE logical_id=?1)))
       OR EXISTS(SELECT 1 FROM conversation_tool_calls WHERE scope='plan' AND turn_id IN (?1,(SELECT attempt_id FROM captain_attempts WHERE logical_id=?1)))
       OR EXISTS(SELECT 1 FROM codemode_pending_approvals WHERE scope='plan' AND turn_id IN (?1,(SELECT attempt_id FROM captain_attempts WHERE logical_id=?1)))",
    )
    .bind(logical)
    .fetch_one(db)
    .await
}
const UNKNOWN: &str =
    "The prompt or a tool may already have run. Review Captain before sending a new message.";
async fn candidate_sqlx(db: &mut SqliteConnection) -> sqlx::Result<Option<(String, String)>> {
    sqlx::query_as(
        "SELECT t.request_id,coalesce(a.attempt_id,t.request_id) FROM plan_turns t
        LEFT JOIN captain_attempts a ON a.logical_id=t.request_id WHERE t.sequence=(SELECT max(sequence) FROM plan_turns)
        AND t.status IN ('interrupted','failed')",
    )
    .fetch_optional(db)
    .await
}
async fn blocker_sqlx(
    db: &mut SqliteConnection,
    root: &Path,
    logical: &str,
    preloaded_catalog: Option<&AgentCatalog>,
) -> sqlx::Result<Option<String>> {
    let (raw, proof, rev, code): (Option<String>, Option<String>, Option<String>, String) =
        sqlx::query_as(
            "SELECT s.selection_json,a.proof,a.registry_revision,t.error_code FROM plan_turns t
             LEFT JOIN plan_answer_selections s USING(request_id) LEFT JOIN captain_attempts a ON a.logical_id=t.request_id WHERE request_id=?",
        )
        .bind(logical)
        .fetch_one(&mut *db)
        .await?;
    let Some(raw) = raw else {
        return Ok(Some(
            "This older Captain turn has no verified selection.".into(),
        ));
    };
    let sel: AgentSelection = decode_json(&raw)?;
    let why = if sel.configuration.agent_id != "pi" {
        Some("This runtime has no verified Captain recovery boundary.")
    } else if code == "harness_auth_required" {
        Some("Check the original provider sign-in.")
    } else if proof.is_none() || effects_sqlx(&mut *db, logical).await? {
        Some(UNKNOWN)
    } else {
        let owned_catalog;
        let active_catalog = if let Some(catalog) = preloaded_catalog {
            catalog
        } else {
            let catalog_root = root.to_owned();
            owned_catalog = tokio::task::spawn_blocking(move || catalog::catalog(&catalog_root))
                .await
                .map_err(|_| invalid())?;
            &owned_catalog
        };
        if !agents::plan_selection_available(&mut *db, active_catalog, &sel).await? {
            Some("The frozen model or profile is unavailable.")
        } else if registry_sqlx(&mut *db, logical)
            .await
            .ok()
            .is_none_or(|s| Some(s.revision) != rev)
        {
            Some("The Project scope or checkout changed.")
        } else {
            let parsed: PiPreOffer = decode_json(&proof.unwrap_or_default())?;
            let validate_root = root.to_owned();
            let model = sel.configuration.model.clone();
            let valid = tokio::task::spawn_blocking(move || {
                parsed
                    .validate_role(&validate_root, model.as_deref(), "captain")
                    .is_ok()
            })
            .await
            .map_err(|_| invalid())?;
            if valid {
                None
            } else {
                Some("The original Pi runtime or account changed.")
            }
        }
    };
    Ok(why.map(str::to_owned))
}
impl Store {
    pub(super) async fn claim_recovery(
        &self,
        request: String,
        target: Target,
    ) -> sqlx::Result<(Value, Option<PlanTurn>)> {
        let root = self.0.parent().ok_or_else(invalid)?.to_owned();
        let mut db = self.connect().await?;
        let mut pinned = None;
        let mut preloaded_catalog = None;
        if let Some((logical, op)) = candidate_sqlx(&mut db).await?
            && op == target.attempt_id
        {
            let catalog_root = root.clone();
            preloaded_catalog = Some(
                tokio::task::spawn_blocking(move || catalog::catalog(&catalog_root))
                    .await
                    .map_err(|_| invalid())?,
            );
            if let Ok(s) = registry_sqlx(&mut db, &logical).await
                && inputs_current_sqlx(&mut db, &root, &logical, &s)
                    .await
                    .unwrap_or(false)
            {
                pinned = Some((logical, s.revision));
            }
        }
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        require_target_sqlx(&mut tx, &request, &target).await?;
        let receipt = |outcome: String, reason: Option<String>| json!({"scope": "captain", "mission_id": target.mission_id, "attempt_id": target.attempt_id, "outcome": outcome, "reason": reason});
        let saved: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT outcome,reason FROM workspace_recovery_results WHERE request_id=? AND mission_id=? AND attempt_id=?",
        )
        .bind(&request)
        .bind(&target.mission_id)
        .bind(&target.attempt_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((outcome, reason)) = saved {
            return Ok((receipt(outcome, reason), None));
        }
        let mission: String =
            sqlx::query_scalar("SELECT mission_id FROM captain_identity WHERE singleton=1")
                .fetch_one(&mut *tx)
                .await?;
        let (mut outcome, mut reason) = (
            "stale",
            Some("This is no longer the current Captain attempt.".to_owned()),
        );
        let mut launch = None;
        if mission == target.mission_id
            && let Some((logical, attempt)) = candidate_sqlx(&mut tx).await?
            && attempt == target.attempt_id
        {
            reason = blocker_sqlx(&mut tx, &root, &logical, preloaded_catalog.as_ref()).await?;
            outcome = "blocked";
            let pinned_matches = if let Some((id, rev)) = &pinned {
                id == &logical
                    && registry_sqlx(&mut tx, &logical)
                        .await
                        .is_ok_and(|s| &s.revision == rev)
            } else {
                false
            };
            if reason.is_none() && !pinned_matches {
                reason = Some("The checkout, pinned input, or workflow changed.".into());
            }
            if reason.is_none() {
                let next = Uuid::new_v4().to_string();
                let updated = sqlx::query(
                    "UPDATE captain_attempts SET attempt_id=?,prior_proof=proof,proof=NULL WHERE logical_id=? AND attempt_id=? AND proof IS NOT NULL",
                )
                .bind(&next)
                .bind(&logical)
                .bind(&attempt)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if updated != 1 {
                    return Err(invalid());
                }
                let updated = sqlx::query(
                    "UPDATE plan_turns SET status='running',error_code=NULL,error_project_id=NULL WHERE request_id=? AND status IN ('interrupted','failed') AND assistant_text=''",
                )
                .bind(&logical)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if updated != 1 {
                    return Err(invalid());
                }
                sqlx::query(
                    "UPDATE explorations SET status='running',error_code=NULL,error_project_id=NULL WHERE request_id=? AND status IN ('interrupted','failed')",
                )
                .bind(&logical)
                .execute(&mut *tx)
                .await?;
                let turn = super::store::turn_by_request_id(&mut tx, &logical).await?;
                launch = Some(turn);
                outcome = "resumed";
            }
        }
        sqlx::query(
            "INSERT INTO workspace_recovery_results(request_id,mission_id,attempt_id,outcome,reason) VALUES (?,?,?,?,?)",
        )
        .bind(&request)
        .bind(&target.mission_id)
        .bind(&target.attempt_id)
        .bind(outcome)
        .bind(&reason)
        .execute(&mut *tx)
        .await?;
        let record = receipt(outcome.to_owned(), reason);
        tx.commit().await?;
        Ok((record, launch))
    }
}
async fn require_target_sqlx(
    db: &mut SqliteConnection,
    request: &str,
    t: &Target,
) -> sqlx::Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workspace_recovery_requests r,json_each(r.targets) j
        WHERE r.request_id=?1 AND json_extract(j.value,'$.scope')='captain' AND json_extract(j.value,'$.mission_id')=?2
        AND json_extract(j.value,'$.attempt_id')=?3)",
    )
    .bind(request)
    .bind(&t.mission_id)
    .bind(&t.attempt_id)
    .fetch_one(db)
    .await?;
    if ok && t.scope == "captain" {
        Ok(())
    } else {
        Err(invalid())
    }
}
impl Plan {
    pub(crate) async fn list_workspace_recovery(&self) -> std::result::Result<Vec<Value>, String> {
        let root = self.harness.root.clone();
        let mut db = self
            .store
            .connect()
            .await
            .map_err(|_| "Captain recovery unavailable")?;
        let result: sqlx::Result<Vec<Value>> = async {
            let Some((logical, attempt)) = candidate_sqlx(&mut db).await? else {
                return Ok(vec![]);
            };
            if !Uuid::parse_str(&attempt).is_ok_and(|v| {
                v.get_version_num() == 4
                    && v.get_variant() == uuid::Variant::RFC4122
                    && v.to_string() == attempt
            }) {
                return Ok(vec![]);
            }
            let mission: String =
                sqlx::query_scalar("SELECT mission_id FROM captain_identity WHERE singleton=1")
                    .fetch_one(&mut db)
                    .await?;
            let mut reason = blocker_sqlx(&mut db, &root, &logical, None).await?;
            // Discovery is advisory. The claim checks the exact attempt again
            // under a transaction. Keep Git inspection outside read locks.
            let inputs_ok = if reason.is_none() {
                match registry_sqlx(&mut db, &logical).await {
                    Ok(s) => inputs_current_sqlx(&mut db, &root, &logical, &s)
                        .await
                        .unwrap_or(false),
                    Err(_) => false,
                }
            } else {
                true
            };
            if reason.is_none() && !inputs_ok {
                reason = Some("The checkout, pinned input, or workflow changed.".into());
            }
            if candidate_sqlx(&mut db).await? != Some((logical, attempt.clone())) {
                return Ok(vec![]);
            }
            Ok(vec![json!({
                "scope": "captain",
                "mission_id": mission,
                "attempt_id": attempt,
                "title": "Captain",
                "state": if reason.is_some() { "blocked" } else { "resumable" },
                "reason": reason,
            })])
        }
        .await;
        result.map_err(|_| "Captain recovery unavailable".into())
    }
    pub(crate) async fn resume_workspace_recovery(
        &self,
        request: String,
        target: Target,
    ) -> std::result::Result<Value, String> {
        let (reply, rx) = oneshot::channel();
        self.queue
            .send(Command::Recover(request, target, reply))
            .await
            .map_err(|_| "Captain is stopping")?;
        rx.await.map_err(|_| "Captain recovery interrupted")?
    }
}
