//! All state changes run inside BEGIN IMMEDIATE. No guard spans Git or a provider call.
use super::{Answer, PermissionProof, WorkerRun, chat, native_resume, restricted};
use crate::{
    builds::git,
    lifecycle_contract::{AttemptKey, BuildKey, PermissionMode, SliceDeclaration, resolve_worker},
    work_slices::{
        claims,
        store::{self as slices, Ledger, Lookup},
    },
};
use rusqlite::{Connection, Error, OptionalExtension, Result, params};
use sakti_protocol::{AgentConfiguration, AgentSelection, ProposalProject, SpecificationRevision};
use serde::de::DeserializeOwned;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) fn parse<T: DeserializeOwned>(raw: String) -> Result<T> {
    serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery)
}

pub(super) fn mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::AskForApproval => "ask_for_approval",
        PermissionMode::AcceptEdits => "accept_edits",
        PermissionMode::FullAccess => "full_access",
    }
}

pub(super) fn mode(c: &Connection, build: &str) -> Result<String> {
    c.query_row(
        "SELECT coalesce((SELECT mode FROM worker_modes WHERE build_id=?),'full_access')",
        [build],
        |r| r.get(0),
    )
}

pub(super) fn mission(c: &Connection, mid: &str) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id=?)",
        [mid],
        |r| r.get(0),
    )
}

// Ready Build, exact approved content and current Project registrations. Re-run inside
// dispatch and completion transactions; never trust the folder path from a prompt.
pub(super) fn authorized(c: &Connection, mid: &str) -> Result<Option<Ledger>> {
    let Some(build) = c
        .query_row(
            "SELECT build_id FROM build_authorizations WHERE mission_id=?",
            [mid],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let Some(ledger) = slices::ledger(c, &build)? else {
        return Ok(None);
    };
    let spec: SpecificationRevision = parse(ledger.specification.clone())?;
    let approved = c
        .query_row(
            "SELECT origin,source_turn_id,content FROM specify_revisions JOIN specify_approvals
         USING(mission_id,revision) WHERE mission_id=? AND revision=?",
            params![mid, ledger.revision],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((origin, source, content)) = approved else {
        return Ok(None);
    };
    if spec.mission_id != mid
        || spec.revision != ledger.revision
        || serde_json::to_value(spec.origin).ok() != Some(serde_json::Value::String(origin))
        || spec.source_turn_id != source
        || spec.content != parse::<sakti_protocol::SpecificationContent>(content)?
    {
        return Ok(None);
    }
    for member in &ledger.members {
        let Some((project, root, common)) = c
            .query_row(
                "SELECT m.project_json,p.root_path,p.common_dir FROM mission_members m
             JOIN projects p USING(project_id) WHERE m.mission_id=? AND m.project_id=?",
                params![mid, member.id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(None);
        };
        let project: ProposalProject = parse(project)?;
        let location: git::Location = parse(member.location.clone())?;
        if project.project_id != member.id
            || project.base_branch != member.base_branch
            || location.root != Path::new(&root)
            || location.common != Path::new(&common)
        {
            return Ok(None);
        }
    }
    Ok(Some(ledger))
}

pub(super) fn all(c: &Connection) -> Result<Vec<String>> {
    c.prepare(
        "SELECT mission_id FROM mission_approvals JOIN build_authorizations USING(mission_id)
               JOIN slice_generations USING(build_id) WHERE slice_generations.state='ready'
               ORDER BY sequence",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

pub(super) fn reconcile(c: &Connection, mid: &str) -> Result<Option<Ledger>> {
    let Some(ledger) = authorized(c, mid)? else {
        return Ok(None);
    };
    let build = &ledger.build;
    c.execute(
        "INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version)
               VALUES(?,'build',1,1)",
        [build],
    )?;
    if !c.query_row(
        "SELECT phase='build' FROM lifecycle_state WHERE build_id=?",
        [build],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    let default = mode(c, build)?;
    let Lookup::Found(snapshot) = slices::lookup(c, mid)? else {
        return Ok(None);
    };
    if snapshot.slices.is_empty() {
        return Ok(Some(ledger));
    }
    let (approved_json, approved) = slices::approved_selection(c, mid)?;
    for item in snapshot.slices {
        if item.retired || !matches!(item.state.as_str(), "prepared" | "needs_attention") {
            continue;
        }
        let slice = item.slice();
        let a = item.attempt.ok_or(Error::InvalidQuery)?;
        if c.query_row(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_current_workers WHERE build_id=? AND slice_id=?)",
            params![build,slice.id], |r| r.get::<_,bool>(0),
        )? { continue; }
        // Only pre-creation failures can lack a stamp. A sentinel can never pass Git verification.
        c.execute(
            "INSERT INTO lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id,
               base_commit,branch,path,directory_id,state,version,permission_mode,error_code)
             VALUES(?,?,?,?,?,?,?,?,?,1,?,?)",
            params![
                a.attempt_id,
                build,
                slice.id,
                slice.project_id,
                a.base_commit,
                a.branch,
                a.path,
                a.directory_id.as_deref().unwrap_or("unreserved"),
                item.state,
                default,
                a.error_code
            ],
        )?;
        c.execute(
            "INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)",
            params![build, slice.id, slice.project_id, a.attempt_id],
        )?;
        // This is the only freeze point. Reopening/resuming an existing binding
        // never reserializes it; retries get their own new binding.
        let effective = resolve_worker(slice.worker.as_ref(), &approved);
        let frozen = if slice.worker.is_some() {
            serde_json::to_string(&effective).map_err(|_| Error::InvalidQuery)?
        } else {
            approved_json.clone()
        };
        c.execute(
            "INSERT INTO worker_control(attempt_id,selection_json) VALUES(?,?)",
            params![a.attempt_id, frozen],
        )?;
    }
    Ok(Some(ledger))
}

pub(super) fn resume(c: &Connection, mid: &str, request: &str) -> Result<bool> {
    if !mission(c, mid)? {
        return Ok(false);
    }
    if c.execute(
        "INSERT OR IGNORE INTO worker_resumes VALUES(?,?)",
        [mid, request],
    )? == 0
    {
        return Ok(true);
    }
    if let Some(ledger) = reconcile(c, mid)? {
        // A stop may have raced the confirmed boundary. Surface the saved prompt,
        // but do not treat it as a grant or clear the common gate.
        c.execute(
            "UPDATE lifecycle_worker_attempts SET state='waiting_permission',error_code=NULL,
             version=version+1 WHERE state IN ('paused','interrupted') AND build_id=?
             AND attempt_id NOT IN (SELECT attempt_id FROM worker_user_pauses)
             AND attempt_id IN (SELECT k.attempt_id FROM worker_control k
               JOIN worker_permissions p USING(attempt_id,permission_id)
               WHERE k.safe=1 AND k.checkpoint IS NOT NULL AND p.decision IS NULL)",
            [&ledger.build],
        )?;
        c.execute(
            "UPDATE worker_control SET intent='resume' WHERE safe=1 AND intent IS NULL
             AND attempt_id IN (SELECT attempt_id FROM lifecycle_current_workers
               JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
               WHERE build_id=? AND state IN ('paused','interrupted'))
             AND NOT EXISTS (SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=worker_control.attempt_id)
             AND (permission_id IS NULL OR EXISTS(SELECT 1 FROM worker_permissions p
               WHERE p.permission_id=worker_control.permission_id AND p.decision IS NOT NULL
               AND p.applied_by IS NULL))
             AND NOT EXISTS(SELECT 1 FROM worker_runs r
               WHERE r.attempt_id=worker_control.attempt_id AND r.reaped=0)",
            [&ledger.build],
        )?;
        if chat::installed(c)? {
            chat::release(c, &ledger.build)?;
        }
    }
    Ok(true)
}

pub(super) fn resume_user_pause(c: &Connection, build: &str, id: &str) -> Result<bool> {
    if c.execute(
        "UPDATE worker_control SET intent='resume' WHERE attempt_id=?1 AND safe=1
           AND intent IS NULL AND permission_id IS NULL AND checkpoint IS NULL
           AND EXISTS(SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=?1)
           AND NOT EXISTS(SELECT 1 FROM worker_runs r WHERE r.attempt_id=?1 AND r.reaped=0)
           AND EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=?2
             AND phase='build' AND resume_required=0)",
        params![id, build],
    )? != 1
    {
        return Ok(false);
    }
    c.execute("DELETE FROM worker_user_pauses WHERE attempt_id=?", [id])?;
    if chat::installed(c)? {
        chat::release_attempt(c, build, Some(id))?;
    }
    Ok(true)
}

pub(super) type ScopeEvidence = BTreeMap<String, Option<bool>>;

pub(super) fn scope_evidence(c: &Connection, root: &Path) -> Result<ScopeEvidence> {
    let operations = c
        .prepare("SELECT operation_id FROM worker_runs WHERE reaped=0")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>>>()?;
    Ok(operations
        .into_iter()
        .map(|operation| {
            let proof = crate::harnesses::worker_scope_proven_empty(root, &operation)
                .unwrap_or(Some(false));
            (operation, proof)
        })
        .collect())
}

pub(super) fn recover(c: &Connection, evidence: &ScopeEvidence) -> Result<()> {
    // Scoped proof overrides even a recycled group. Absence of a scoped
    // receipt alone keeps legacy suspension rules; an unobserved row blocks.
    let cleaned = |op: &str, group: Option<i32>, never_launched: bool| match evidence.get(op) {
        Some(Some(value)) => *value,
        Some(None) => group.map_or(never_launched, super::runtime::gone),
        None => false,
    };
    // The Host lock excludes a live predecessor. A new session cannot own
    // the prior process's blocked call. Never consume even an accepted answer.
    if action_schema(c)? {
        c.execute(
            "UPDATE worker_action_requests SET disposition='abandoned' WHERE disposition='open'",
            [],
        )?;
    }
    let unconfirmed = c
        .prepare(
            "SELECT operation_id,process_group FROM worker_runs WHERE reaped=0
         AND error_code='reap_unconfirmed'",
        )?
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i32>>(1)?))
        })?
        .collect::<Result<Vec<_>>>()?;
    for (op, group) in unconfirmed {
        if cleaned(&op, group, false) {
            c.execute("UPDATE worker_runs SET reaped=1 WHERE operation_id=?", [op])?;
        }
    }
    let rows = c
        .prepare(
            "SELECT w.attempt_id,k.intent,r.operation_id,r.dispatch,r.process_group,k.safe
         FROM lifecycle_worker_attempts w JOIN worker_control k USING(attempt_id)
         JOIN worker_runs r USING(attempt_id)
         WHERE w.state IN ('starting','running','pausing') AND r.reaped=0",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<i32>>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>>>()?;
    for (id, intent, op, dispatch, group, safe) in rows {
        // Never signal a reused process ID. An unproven live group holds its slot.
        let gone = cleaned(&op, group, true);
        let cancelled = intent.as_deref() == Some("cancel");
        let user_pause = user_paused(c, &id)?;
        let safe = gone && dispatch == "not_dispatched" && safe && !cancelled;
        let code = if !gone {
            "reap_unconfirmed"
        } else if cancelled {
            "user_cancelled"
        } else if safe {
            "host_interrupted"
        } else {
            "dispatch_uncertain"
        };
        c.execute(
            "UPDATE worker_runs SET error_code=?,reaped=? WHERE operation_id=?",
            params![code, gone, op],
        )?;
        c.execute(
            "UPDATE worker_control SET intent=NULL,safe=? WHERE attempt_id=?",
            params![safe, id],
        )?;
        c.execute(
            "UPDATE lifecycle_worker_attempts SET state=?,version=version+1,error_code=?
                   WHERE attempt_id=?",
            params![
                if cancelled {
                    "cancelled"
                } else if user_pause && gone {
                    "paused"
                } else {
                    "interrupted"
                },
                code,
                id
            ],
        )?;
        if !safe && chat::active(c, &id)? {
            let status = if dispatch == "not_dispatched" && gone {
                "undelivered"
            } else {
                "uncertain"
            };
            if user_pause && !cancelled {
                chat::hold(c, &id, status)?;
            } else {
                chat::retire(c, &id, status)?;
            }
        }
    }
    if chat::installed(c)? {
        chat::park(c)?;
    }
    if native_resume::timeout_installed(c)? {
        // A restart between Resume All and launch must still require Resume All.
        c.execute(
            "UPDATE worker_control SET intent=NULL WHERE intent='resume'
             AND attempt_id IN (SELECT d.attempt_id FROM worker_native_dispatches d
               JOIN worker_native_timeout_recoveries t USING(operation_id))",
            [],
        )?;
        c.execute(
            "UPDATE lifecycle_worker_attempts AS w SET state='interrupted',
             version=version+1,error_code='runtime_timeout'
             WHERE state='prepared' AND EXISTS (
               SELECT 1 FROM worker_native_dispatches d
               JOIN worker_native_timeout_recoveries t USING(operation_id)
               JOIN worker_control k USING(attempt_id)
               WHERE d.attempt_id=w.attempt_id AND k.safe=1
                 AND NOT EXISTS (SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id
                   AND (r.reaped=0 OR (r.generation>d.generation AND r.dispatch!='not_dispatched'))))",
            [],
        )?;
    }
    Ok(())
}

fn user_paused(c: &Connection, id: &str) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_user_pauses WHERE attempt_id=?)",
        [id],
        |r| r.get(0),
    )
}

#[derive(Clone)]
pub(super) struct Job {
    pub run: WorkerRun,
    pub ledger: Ledger,
    pub branch: String,
    pub directory: String,
    pub pin: String,
    pub boundary: Option<String>,
    pub finalize: bool,
    pub generation: u64,
    pub binding: Option<native_resume::Binding>,
    pub previous_selection: AgentSelection,
    pub(super) phase: (u32, u64),
    pub(super) workspace: bool,
}

fn phase(c: &Connection, build: &str) -> Result<Option<(u32, u64)>> {
    c.query_row(
        "SELECT round,version FROM lifecycle_state
                 WHERE build_id=? AND phase='build' AND resume_required=0",
        [build],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

pub(super) fn dependencies(c: &Connection, build: &str, slice: &SliceDeclaration) -> Result<bool> {
    for dep in &slice.depends_on {
        if !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_integrations
             JOIN lifecycle_current_workers USING(attempt_id,build_id,slice_id,project_id)
             JOIN lifecycle_worker_attempts USING(attempt_id,build_id,slice_id,project_id)
             WHERE build_id=? AND slice_id=? AND state='completed')",
            params![build, dep],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn claim(c: &Connection, slot: bool, paused: &[String]) -> Result<Option<Job>> {
    let chats = chat::installed(c)?;
    // A sealed, empty boundary owns no process. Two live Workers (or lost
    // reap evidence) must still block every *launch*, not this Git-only CAS.
    let launch = slot
        && c.query_row("SELECT count(*) FROM worker_runs WHERE reaped=0 AND operation_id NOT IN (SELECT value FROM json_each(?1))", [serde_json::to_string(paused).map_err(|_|Error::InvalidQuery)?], |r| {
            r.get::<_, usize>(0)
        })? < 2;
    if chats {
        chat::sweep(c)?;
    }
    if !launch && (!chats || !chat::closing(c)?) {
        return Ok(None);
    }
    let mut ledgers = Vec::new();
    for mid in all(c)? {
        if let Some(ledger) = reconcile(c, &mid)? {
            ledgers.push(ledger);
        }
    }
    // Racing with the v8 pump is safe: the same schedule and immediate writer lock guard both.
    if launch
        && let Some(target) = claims::candidate(c, &BTreeSet::new())?
        && target.resume
    {
        claims::promote(c, &target)?;
    }
    for ledger in ledgers {
        let build = &ledger.build;
        let Some(phase) = phase(c, build)? else {
            continue;
        };
        let Lookup::Found(snapshot) = slices::lookup(c, &ledger.mission)? else {
            continue;
        };
        if snapshot.slices.is_empty() {
            continue;
        }
        let (_, approved) = slices::approved_selection(c, &ledger.mission)?;
        if !slices::enabled(c, build)? {
            continue;
        }
        let held = crate::work_slices::adjustment::held(c, build)?;
        for item in snapshot.slices {
            if item.retired || held.contains(&item.slice().id) {
                continue;
            }
            let slice = item.slice();
            let Some(a) = item.attempt else { continue };
            if item.state != "prepared" || !dependencies(c, build, &slice)? {
                continue;
            }
            let Some((version, selection, checkpoint, permission)) = c
                .query_row(
                    "SELECT w.version,k.selection_json,k.checkpoint,k.permission_id
                 FROM lifecycle_current_workers x
                 JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
                 JOIN worker_control k USING(attempt_id)
                 WHERE x.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?
                   AND w.state='prepared' AND k.safe=1 AND k.intent IS NULL
                 AND NOT EXISTS (SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=w.attempt_id)
                 AND NOT EXISTS (SELECT 1 FROM lifecycle_completed_attempts d
                   WHERE d.attempt_id=w.attempt_id)
                 AND NOT EXISTS (SELECT 1 FROM worker_runs r
                   WHERE r.attempt_id=w.attempt_id AND r.reaped=0)
                 AND NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
                   WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id)",
                    params![a.attempt_id, build, slice.id, slice.project_id],
                    |r| {
                        Ok((
                            r.get::<_, u64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                        ))
                    },
                )
                .optional()?
            else {
                continue;
            };
            let next = if chats {
                let Some(next) = chat::next(c, &a.attempt_id)? else {
                    continue;
                };
                next
            } else {
                chat::Next::default()
            };
            if !launch && !next.finalize() {
                continue;
            }
            let original: AgentSelection = parse(selection)?;
            if original != resolve_worker(slice.worker.as_ref(), &approved)
                || !profile_matches(c, &original)?
            {
                c.execute(
                    "UPDATE lifecycle_worker_attempts SET state='needs_attention',
                       version=version+1,error_code='stale_state'
                     WHERE attempt_id=? AND version=? AND state='prepared'",
                    params![a.attempt_id, version],
                )?;
                continue;
            }
            let previous = chat::effective_selection(c, &a.attempt_id)?;
            let selected_model = match &next.follow_up {
                Some(turn) => chat::requested_selection(c, turn.message_sequence)?
                    .unwrap_or_else(|| original.clone()),
                None => previous.clone(),
            };
            // The v10 fake continuation is not authorization for a real tool.
            if (permission.is_some() && (action_schema(c)? || mode(c, build)? != "full_access"))
                || (next.boundary.is_some() && (checkpoint.is_some() || permission.is_some()))
            {
                c.execute(
                    "UPDATE worker_control SET safe=0,intent=NULL WHERE attempt_id=?",
                    [&a.attempt_id],
                )?;
                c.execute(
                    "UPDATE lifecycle_worker_attempts SET state='needs_attention',
                     version=version+1,error_code='fresh_approval_required' WHERE attempt_id=?",
                    [&a.attempt_id],
                )?;
                continue;
            }
            let answer = permission.map(|permission_id| {
                let allow = c.query_row("SELECT decision='allow' FROM worker_permissions WHERE
                      permission_id=? AND attempt_id=? AND decision IS NOT NULL AND applied_by IS NULL",
                    params![permission_id,a.attempt_id], |r| r.get(0))?;
                Ok::<_,Error>(Answer { permission_id, allow })
            }).transpose()?;
            let finalize = next.finalize();
            let (generation, operation) = if finalize {
                // Read-only snapshot until the final Git check and publication CAS.
                (version, String::new())
            } else {
                (
                    version.checked_add(1).ok_or(Error::InvalidQuery)?,
                    Uuid::new_v4().to_string(),
                )
            };
            let selected = mode(c, build)?;
            let handoff = previous.configuration.agent_id != selected_model.configuration.agent_id
                || (next.follow_up.is_some() && chat::stopped_boundary(c, &a.attempt_id)?);
            let native_epoch = if handoff {
                Some(operation.clone())
            } else {
                chat::native_epoch(c, &a.attempt_id)?
            };
            let run = WorkerRun {
                build: BuildKey {
                    mission_id: ledger.mission.clone(),
                    build_id: build.clone(),
                    spec_revision: ledger.revision,
                },
                attempt: AttemptKey {
                    attempt_id: a.attempt_id.clone(),
                    build_id: build.clone(),
                    slice_id: slice.id.clone(),
                    project_id: slice.project_id.clone(),
                },
                data_root: PathBuf::new(),
                cwd: PathBuf::from(&a.path),
                selection: selected_model,
                native_epoch,
                specification: parse(ledger.specification.clone())?,
                required_skills: String::new(),
                operation_id: operation,
                permission_mode: parse(format!("\"{selected}\""))?,
                checkpoint,
                answer,
                slice,
                follow_up: next.follow_up,
            };
            if !finalize {
                if c.execute(
                    "UPDATE lifecycle_worker_attempts SET state='starting',version=?,
                     permission_mode=?,error_code=NULL WHERE attempt_id=? AND version=? AND state='prepared'",
                    params![generation, selected, a.attempt_id, version],
                )? != 1
                {
                    return Err(Error::InvalidQuery);
                }
                super::handoff::capture(c, &run)?;
                c.execute(
                    "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch)
                     VALUES(?,?,?,'not_dispatched')",
                    params![run.operation_id, a.attempt_id, generation],
                )?;
                chat::bind(c, &run)?;
                chat::bind_model(c, &run, &previous)?;
            }
            let job = Job {
                binding: native_resume::binding(c, &run)?,
                workspace: false,
                previous_selection: previous,
                run,
                ledger: ledger.clone(),
                branch: a.branch,
                pin: a.base_commit,
                boundary: next.boundary,
                finalize,
                directory: a.directory_id.ok_or(Error::InvalidQuery)?,
                generation,
                phase,
            };
            if !finalize {
                super::workspace::capture(c, &job)?;
            }
            if finalize && !valid(c, &job, "prepared")? {
                continue;
            }
            return Ok(Some(job));
        }
    }
    Ok(None)
}

// The inherited Mission snapshot is immutable. A profile is provenance,
// never permission to use its current configuration instead. Check again
// inside the dispatch CAS as well as at claim time.
fn profile_matches(c: &Connection, selection: &AgentSelection) -> Result<bool> {
    let Some(profile) = &selection.profile_id else {
        return Ok(true);
    };
    let stored: Option<String> = c
        .query_row(
            "SELECT configuration FROM agents_profiles WHERE profile_id=?",
            [profile],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored
        .map(parse::<AgentConfiguration>)
        .transpose()?
        .as_ref()
        == Some(&selection.configuration))
}

// In the caller's transaction, bind the graph and its exact reservation to
// the current attempt. Both decision and send/claim paths must re-prove this.
pub(super) fn current_selection(
    c: &Connection,
    mid: &str,
    build: &str,
    attempt: &str,
) -> Result<Option<(SliceDeclaration, AgentSelection)>> {
    let Lookup::Found(graph) = slices::lookup(c, mid)? else {
        return Ok(None);
    };
    if graph.build_id != build {
        return Ok(None);
    }
    let held = crate::work_slices::adjustment::held(c, build)?;
    let Some(item) = graph.slices.iter().find(|item| {
        !item.retired
            && !held.contains(&item.slice().id)
            && item.state == "prepared"
            && item
                .attempt
                .as_ref()
                .is_some_and(|a| a.attempt_id == attempt)
    }) else {
        return Ok(None);
    };
    let slice = item.slice();
    let Some(frozen) = c
        .query_row(
            "SELECT k.selection_json FROM lifecycle_current_workers x
         JOIN lifecycle_worker_attempts w USING(attempt_id,build_id,slice_id,project_id)
         JOIN worker_control k USING(attempt_id)
         WHERE x.attempt_id=? AND x.build_id=? AND x.slice_id=? AND x.project_id=?",
            params![attempt, build, slice.id, slice.project_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let (_, approved) = slices::approved_selection(c, mid)?;
    let expected = resolve_worker(slice.worker.as_ref(), &approved);
    Ok(
        (parse::<AgentSelection>(frozen)? == expected && profile_matches(c, &expected)?)
            .then_some((slice, expected)),
    )
}

pub(super) fn valid(c: &Connection, job: &Job, expected: &str) -> Result<bool> {
    let key = &job.run.attempt;
    let effective = mode(c, &key.build_id)?;
    let initial = mode_name(job.run.permission_mode);
    let broadened = expected=="running" && matches!((initial,effective.as_str()),
        ("ask_for_approval","accept_edits"|"full_access") | ("accept_edits","full_access"))
        && c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='codemode_runs')",[],|r|r.get::<_,bool>(0))?
        && c.query_row("SELECT EXISTS(SELECT 1 FROM codemode_runs WHERE scope='worker' AND conversation_id=?1 AND turn_id=?2)",
             params![key.attempt_id,job.run.operation_id],|r|r.get::<_,bool>(0))?;
    if authorized(c, &job.ledger.mission)?.as_ref() != Some(&job.ledger)
        || (if job.workspace {
            !super::workspace::running_authority(c, job)? || effective != initial
        } else {
            phase(c, &key.build_id)? != Some(job.phase)
        })
        || !dependencies(c, &key.build_id, &job.run.slice)?
        || (effective != initial && !broadened)
        || !chat::valid(c, job)?
    {
        return Ok(false);
    }
    let Some((declaration, selection)) =
        current_selection(c, &job.ledger.mission, &key.build_id, &key.attempt_id)?
    else {
        return Ok(false);
    };
    let execution_selection = if job.finalize {
        chat::effective_selection(c, &key.attempt_id)?
    } else {
        let raw = c
            .query_row(
                "SELECT selection FROM worker_operation_models WHERE operation_id=?",
                [&job.run.operation_id],
                |r| r.get(0),
            )
            .optional()?;
        raw.map(parse).transpose()?.unwrap_or(selection)
    };
    if declaration != job.run.slice || execution_selection != job.run.selection {
        return Ok(false);
    }
    // Never turn an orphaned live approval into a fresh prompt or result.
    // During a running turn the action protocol itself owns the pending CAS.
    if job.boundary.is_some()
        && expected != "running"
        && action_schema(c)?
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_action_requests
             WHERE attempt_id=? AND disposition='open')",
            [&key.attempt_id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(false);
    }
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts w
         JOIN lifecycle_current_workers x USING(attempt_id,build_id,slice_id,project_id)
         JOIN slice_attempts a USING(attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id)
         JOIN worker_control k USING(attempt_id)
         JOIN build_authorizations b USING(build_id)
         JOIN mission_approvals m USING(mission_id)
         WHERE w.attempt_id=? AND w.build_id=? AND w.slice_id=? AND w.project_id=?
           AND w.version=? AND w.state=? AND w.base_commit=? AND w.branch=? AND w.path=?
           AND w.directory_id=? AND w.permission_mode=?
           AND (k.intent IS NULL OR (w.state='pausing' AND k.intent='pause'
             AND EXISTS (SELECT 1 FROM worker_user_pauses u WHERE u.attempt_id=w.attempt_id)))
           AND m.mission_id=? AND a.state='prepared'
           AND (? OR EXISTS (SELECT 1 FROM worker_runs r WHERE r.attempt_id=w.attempt_id
             AND r.operation_id=? AND r.generation=w.version AND r.reaped=0))
           AND NOT EXISTS (SELECT 1 FROM lifecycle_completed_attempts d
             WHERE d.attempt_id=w.attempt_id)
           AND NOT EXISTS (SELECT 1 FROM lifecycle_integrations i
             WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id))",
        params![key.attempt_id,key.build_id,key.slice_id,key.project_id,job.generation,expected,
                job.pin,job.branch,job.run.cwd.to_str(),job.directory,mode_name(job.run.permission_mode),
                job.ledger.mission,job.finalize,job.run.operation_id],
        |r| r.get(0),
    )
}

pub(super) fn begin(c: &Connection, job: &Job) -> Result<bool> {
    let id = &job.run.attempt.attempt_id;
    if job.finalize
        || !valid(c, job, "starting")?
        || native_resume::binding(c, &job.run)? != job.binding
    {
        return Ok(false);
    }
    // Unknown *before* handing anything to the port. A crash cannot imply non-dispatch.
    c.execute(
        "UPDATE worker_runs SET dispatch='unknown' WHERE operation_id=?",
        [&job.run.operation_id],
    )?;
    c.execute("UPDATE worker_control SET safe=0 WHERE attempt_id=?", [id])?;
    c.execute(
        "UPDATE lifecycle_worker_attempts SET state='running' WHERE attempt_id=?",
        [id],
    )?;
    Ok(true)
}

pub(super) fn intent(c: &Connection, job: &Job) -> Result<Option<String>> {
    c.query_row(
        "SELECT intent FROM worker_control WHERE attempt_id=?",
        [&job.run.attempt.attempt_id],
        |r| r.get(0),
    )
}

#[derive(Default)]
pub(super) struct Exit {
    pub launched: bool,
    pub native: Option<native_resume::Turn>,
    pub sent: bool,
    pub activity_start: Option<u64>,
    pub interrupted: bool,
    pub reap_failed: bool,
    pub error: Option<&'static str>,
    pub result: Option<String>,
    pub stop_boundary: Option<String>,
    pub stop_blocker: Option<&'static str>,
    pub recovery: Option<String>,
    pub parked: Option<String>,
    pub permission: Option<String>,
    pub pending: Option<(PermissionProof, tokio::sync::oneshot::Sender<bool>)>,
}

// Both completion paths use this one immutable receipt. The caller holds
// the writer lock and has just revalidated the observed Git result.
fn publish(c: &Connection, id: &str, oid: &str) -> Result<()> {
    c.execute(
        "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
        params![id, oid],
    )?;
    Ok(())
}

pub(super) fn finalize(
    c: &Connection,
    job: &Job,
    observed: std::result::Result<String, &'static str>,
) -> Result<()> {
    let id = &job.run.attempt.attempt_id;
    if !job.finalize || !valid(c, job, "prepared")? {
        // A pause, mode switch, restart gate, replacement or another winner
        // invalidates this snapshot. Do not mutate the newer generation.
        return Ok(());
    }
    let error = match observed {
        Ok(oid) if job.boundary.as_ref() == Some(&oid) => {
            publish(c, id, &oid)?;
            None
        }
        Ok(_) => Some("worktree_changed"),
        Err(code) => Some(code),
    };
    if c.execute(
        "UPDATE lifecycle_worker_attempts SET state=?,error_code=?,version=version+1
         WHERE attempt_id=? AND version=? AND state='prepared'",
        params![
            if error.is_some() {
                "needs_attention"
            } else {
                "completed"
            },
            error,
            id,
            job.generation
        ],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    c.execute("UPDATE worker_control SET safe=0 WHERE attempt_id=?", [id])?;
    chat::close(c, id)
}

// A manual stop also accepts a reply already completed under current authority.
pub(super) fn finish(
    c: &Connection,
    job: &Job,
    out: &Exit,
) -> Result<(&'static str, Option<&'static str>, bool)> {
    let id = &job.run.attempt.attempt_id;
    let op = &job.run.operation_id;
    let control = intent(c, job)?;
    let user_pause = user_paused(c, id)? && control.as_deref() != Some("cancel");
    super::activity::finish(c, op)?;
    let (unanswered, granted) = if action_schema(c)? {
        let abandoned = c.execute(
            "UPDATE worker_action_requests SET disposition='abandoned'
             WHERE operation_id=? AND disposition='open'",
            [op],
        )?;
        let granted = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_action_receipts
             WHERE operation_id=? AND decision='allow')",
            [op],
            |r| r.get::<_, bool>(0),
        )?;
        (abandoned > 0, granted)
    } else {
        (false, false)
    };
    let chatting = chat::active(c, id)?;
    let recovery = out.recovery.as_ref().zip(out.native.as_ref()).filter(|_| {
        !chatting
            && !out.interrupted
            && !out.reap_failed
            && !unanswered
            && !granted
            && control.is_none()
            && out.error == Some("runtime_timeout")
    });
    let recovery = if recovery.is_some()
        && native_resume::timeout_installed(c)?
        && valid(c, job, "running")?
    {
        recovery
    } else {
        None
    };
    // A legacy checkpoint is not proof that a dispatched chat can be resent.
    let safe = out.error != Some("reap_unconfirmed")
        && !unanswered
        && !granted
        && (!out.sent || (out.parked.is_some() && job.run.follow_up.is_none()));
    let stopped_clean = out.stop_boundary.as_ref().filter(|_| {
        user_pause
            && !unanswered
            && !granted
            && !out.reap_failed
            && out.error == Some("runtime_cancelled")
    });
    let stopped_clean = if stopped_clean.is_some()
        && valid(c, job, "pausing")?
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM worker_runs r
               JOIN worker_native_dispatches d USING(operation_id)
               WHERE r.operation_id=? AND r.dispatch='dispatched')",
            [op],
            |row| row.get::<_, bool>(0),
        )? {
        stopped_clean
    } else {
        None
    };
    let completed_before_stop = !job.workspace
        && user_pause
        && chatting
        && !unanswered
        && !granted
        && !out.reap_failed
        && out.error.is_none()
        && valid(c, job, "pausing")?
        && match &out.result {
            Some(oid) => chat::advance(c, job, oid)?,
            None => false,
        };
    let rejected_switch = job.previous_selection != job.run.selection
        && chatting
        && safe
        && !out.sent
        && !out.reap_failed
        && !out.interrupted
        && control.is_none()
        && !user_pause
        && matches!(
            out.error,
            Some(
                "policy_unsupported"
                    | "unsupported_configuration"
                    | "auth_required"
                    | "runtime_unavailable"
            )
        );
    let prompt = out.permission.as_deref();
    let (state, error) = if out.reap_failed || out.error == Some("reap_unconfirmed") {
        ("needs_attention", Some("reap_unconfirmed"))
    } else if control.as_deref() == Some("cancel") {
        ("cancelled", Some("user_cancelled"))
    } else if user_pause {
        (
            "paused",
            if stopped_clean.is_some() {
                Some("user_cancelled")
            } else {
                if !safe && !completed_before_stop {
                    Some(out.stop_blocker.unwrap_or("dispatch_uncertain"))
                } else {
                    None
                }
            },
        )
    } else if out.interrupted {
        (
            "interrupted",
            Some(if safe {
                "host_interrupted"
            } else {
                "dispatch_uncertain"
            }),
        )
    } else if control.as_deref() == Some("pause") {
        if safe && prompt.is_some() && out.parked.is_some() {
            ("waiting_permission", None)
        } else {
            ("paused", (!safe).then_some("dispatch_uncertain"))
        }
    } else if rejected_switch {
        chat::hold(c, id, "undelivered")?;
        ("prepared", out.error)
    } else if unanswered {
        ("needs_attention", Some("fresh_approval_required"))
    } else if granted && (out.error.is_some() || out.parked.is_some() || out.result.is_none()) {
        ("needs_attention", Some("permission_action_uncertain"))
    } else if recovery.is_some() {
        ("interrupted", Some("runtime_timeout"))
    } else if let Some(code) = out.error {
        let state = match code {
            "policy_unsupported" if !out.sent => "paused",
            "worktree_changed" | "stale_state" | "dirty_worktree" | "unproven_pause" => {
                "needs_attention"
            }
            _ => "failed",
        };
        (state, Some(code))
    } else if !valid(c, job, "running")? {
        ("needs_attention", Some("stale_state"))
    } else if out.parked.is_some() && job.run.follow_up.is_some() {
        ("needs_attention", Some("unproven_pause"))
    } else if out.parked.is_some() {
        (
            if prompt.is_some() {
                "waiting_permission"
            } else {
                "paused"
            },
            None,
        )
    } else if prompt.is_some() {
        ("needs_attention", Some("unproven_pause"))
    } else if let Some(oid) = &out.result {
        if chatting {
            if chat::advance(c, job, oid)? {
                ("prepared", None)
            } else {
                ("needs_attention", Some("protocol_error"))
            }
        } else {
            publish(c, id, oid)?;
            ("completed", None)
        }
    } else {
        ("needs_attention", Some("worktree_changed"))
    };
    if c.execute(
        "UPDATE worker_runs SET reaped=?,dispatch=CASE WHEN ? THEN dispatch ELSE ? END,error_code=?
         WHERE operation_id=? AND attempt_id=? AND generation=? AND reaped=0",
        params![
            !out.reap_failed,
            out.reap_failed || (chatting && out.sent),
            if out.sent {
                "dispatched"
            } else {
                "not_dispatched"
            },
            error,
            op,
            id,
            job.generation
        ],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    if (state == "prepared" || completed_before_stop)
        && !rejected_switch
        && let Some(turn) = &out.native
    {
        native_resume::advance(
            c,
            job,
            turn,
            out.result.as_deref().ok_or(Error::InvalidQuery)?,
        )?;
    }
    if let Some((oid, turn)) = recovery {
        c.execute(
            "INSERT INTO worker_native_timeout_recoveries VALUES(?,?)",
            params![op, oid],
        )?;
        native_resume::advance(c, job, turn, oid)?;
    }
    if let Some(oid) = stopped_clean {
        chat::stop_boundary(c, job, oid)?;
    }
    let resumable =
        (safe || recovery.is_some() || stopped_clean.is_some() || completed_before_stop)
            && !out.reap_failed;
    if chatting
        && state != "prepared"
        && !(resumable && matches!(state, "paused" | "interrupted" | "waiting_permission"))
    {
        let claimed = if out.reap_failed
            || out.error == Some("dispatch_uncertain")
            || (out.sent && (out.interrupted || control.is_some()))
        {
            "uncertain"
        } else if !out.sent {
            "undelivered"
        } else {
            "failed"
        };
        if user_pause {
            chat::hold(c, id, claimed)?;
        } else {
            chat::retire(c, id, claimed)?;
        }
    }
    // A provider dispatch is not an action-use receipt. Legacy rows remain
    // historical only; the new per-action CAS below is the sole claim path.
    let mut checkpoint = out.parked.as_deref();
    let mut waiting = prompt;
    if !out.sent {
        checkpoint = job.run.checkpoint.as_deref();
        waiting = job.run.answer.as_ref().map(|a| a.permission_id.as_str());
    }
    c.execute(
        "UPDATE worker_control SET intent=NULL,checkpoint=?,permission_id=?,safe=?
               WHERE attempt_id=?",
        params![checkpoint, waiting, state == "prepared" || resumable, id],
    )?;
    // Never alter a newer version. Preserve dispatch and reap evidence even if it moved.
    let attempt_updated = c.execute(
        "UPDATE lifecycle_worker_attempts SET state=?,error_code=?,version=version+1
               WHERE attempt_id=? AND version=? AND state IN ('starting','running','pausing')",
        params![
            state,
            if rejected_switch { None } else { error },
            id,
            job.generation
        ],
    )? == 1;
    if attempt_updated
        && (!user_pause || error == Some("reap_unconfirmed"))
        && matches!(state, "failed" | "needs_attention")
        && !matches!(
            error,
            Some("dirty_worktree" | "reply_too_large" | "protocol_error")
        )
    {
        c.execute(
            "INSERT INTO worker_leader_notices(event_id,attempt_id,kind) VALUES(?,?,'worker_blocked')
             ON CONFLICT(attempt_id,kind) DO NOTHING",
            params![Uuid::new_v4().to_string(), id],
        )?;
    }
    Ok((state, error, attempt_updated))
}

pub(super) fn action_schema(c: &Connection) -> Result<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema
         WHERE type='table' AND name='worker_action_requests')",
        [],
        |r| r.get(0),
    )
}

fn unchanged(path: &Path, directory: &str) -> bool {
    git::exact(path).is_ok() && git::stamp(path).is_ok_and(|s| s == directory)
}

fn current_proof(c: &Connection, job: &Job, proof: &PermissionProof) -> Result<bool> {
    let run = &job.run;
    Ok(run.selection.configuration.agent_id == "pi"
        && run.permission_mode != PermissionMode::FullAccess
        && run.answer.is_none()
        && run.checkpoint.is_none()
        && proof.attempt_id == run.attempt.attempt_id
        && slices::uuid(&proof.permission_id).as_ref() == Some(&proof.permission_id)
        && proof.action_sha256.len() == 64
        && proof
            .action_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && restricted::context(run, &job.directory).as_ref() == Some(&proof.context_sha256)
        && unchanged(&run.cwd, &job.directory)
        && mode(c, &run.build.build_id)? == mode_name(run.permission_mode)
        && valid(c, job, "running")?)
}

// BEGIN IMMEDIATE belongs to the caller. Only one exact request can be open.
// This cannot publish a decision or grant based on assistant output or a label.
pub(super) fn request_action(
    c: &Connection,
    job: &Job,
    proof: &PermissionProof,
    summary: &str,
    automatic: bool,
) -> Result<bool> {
    if summary.trim().is_empty()
        || summary.len() > 1024
        || summary.chars().any(char::is_control)
        || !current_proof(c, job, proof)?
    {
        return Ok(false);
    }
    let run = &job.run;
    Ok(c.execute(
        "INSERT INTO worker_action_requests(
           permission_id,attempt_id,operation_id,action_sha256,context_sha256,summary,mode,
           selection_json,path,directory_id,checkpoint,base_commit,branch,round,phase_version,
           automatic,decision)
         SELECT ?1,k.attempt_id,r.operation_id,?2,?3,?4,?5,k.selection_json,?6,?7,k.checkpoint,
                ?8,?9,?10,?11,?12,CASE WHEN ?12 THEN 'allow' END
         FROM worker_control k JOIN worker_runs r USING(attempt_id)
         WHERE k.attempt_id=?13 AND r.operation_id=?14 AND r.reaped=0
           AND r.process_group IS NOT NULL AND r.dispatch='dispatched'
           AND k.permission_id IS NULL AND k.checkpoint IS NULL
           AND NOT EXISTS(SELECT 1 FROM worker_permissions WHERE permission_id=?1)
           AND (SELECT count(*) FROM worker_action_requests WHERE operation_id=?14)<128",
        params![
            proof.permission_id,
            proof.action_sha256,
            proof.context_sha256,
            summary,
            mode_name(run.permission_mode),
            run.cwd.to_str(),
            job.directory,
            job.pin,
            job.branch,
            job.phase.0,
            job.phase.1,
            automatic,
            proof.attempt_id,
            run.operation_id
        ],
    )? == 1)
}

pub(super) fn pending_action(c: &Connection, id: &str) -> Result<Option<(String, String)>> {
    if !action_schema(c)? {
        return Ok(None);
    }
    c.query_row(
        "SELECT permission_id,summary FROM worker_live_actions
         WHERE attempt_id=? AND decision IS NULL AND automatic=0",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

// HTTP answers are durable decisions only. Never reserve a slot, redispatch,
// or use a decision to authorize a pending call in another provider process.
pub(super) fn decide(
    c: &Connection,
    id: &str,
    permission: &str,
    decision: &str,
) -> Result<std::result::Result<bool, &'static str>> {
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM worker_action_requests WHERE attempt_id=?1 AND permission_id=?2)
          OR EXISTS(SELECT 1 FROM worker_permissions WHERE attempt_id=?1 AND permission_id=?2)",
        [id, permission],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok(Err("permission_not_found"));
    }
    let Some((path, directory, prior)) = c
        .query_row(
            "SELECT path,directory_id,decision FROM worker_live_actions
             WHERE attempt_id=? AND permission_id=? AND automatic=0",
            [id, permission],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?
    else {
        return Ok(Err("stale_state"));
    };
    if !unchanged(Path::new(&path), &directory) {
        return Ok(Err("stale_state"));
    }
    if let Some(previous) = prior {
        return Ok(if previous == decision {
            Ok(false)
        } else {
            Err("stale_state")
        });
    }
    let updated = c.execute(
        "UPDATE worker_action_requests SET decision=?
         WHERE permission_id=? AND attempt_id=? AND disposition='open' AND decision IS NULL",
        params![decision, permission, id],
    )?;
    Ok(if updated == 1 {
        Ok(true)
    } else {
        Err("stale_state")
    })
}

// Missing or mismatched proof is not an outstanding decision. Distinguish it
// from a still-live, unanswered request so the bridge cannot wait on stale data.
pub(super) fn decision(c: &Connection, op: &str, proof: &PermissionProof) -> Result<Option<bool>> {
    c.query_row(
        "SELECT decision='allow' FROM worker_live_actions
         WHERE permission_id=? AND attempt_id=? AND operation_id=?
           AND action_sha256=? AND context_sha256=?",
        params![
            proof.permission_id,
            proof.attempt_id,
            op,
            proof.action_sha256,
            proof.context_sha256
        ],
        |r| r.get(0),
    )
}

pub(super) fn authorize(
    c: &Connection,
    job: &Job,
    proof: &PermissionProof,
    allow: bool,
) -> Result<bool> {
    let op = &job.run.operation_id;
    if !current_proof(c, job, proof)? || decision(c, op, proof)? != Some(allow) {
        return Ok(false);
    }
    if c.execute(
        "UPDATE worker_action_requests SET disposition='claimed'
         WHERE permission_id=? AND attempt_id=? AND operation_id=? AND action_sha256=?
           AND context_sha256=? AND decision=? AND disposition='open'",
        params![
            proof.permission_id,
            proof.attempt_id,
            op,
            proof.action_sha256,
            proof.context_sha256,
            if allow { "allow" } else { "deny" }
        ],
    )? != 1
    {
        return Ok(false);
    }
    if c.execute(
        "INSERT INTO worker_action_receipts
         SELECT permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision
         FROM worker_action_requests WHERE permission_id=? AND disposition='claimed'",
        [&proof.permission_id],
    )? != 1
    {
        return Err(Error::InvalidQuery);
    }
    Ok(true)
}
