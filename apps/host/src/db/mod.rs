//! The Host's two startup transactions are intentionally separate. The locked
//! Plan store migrates and recovers first. Only after preflight does Services
//! apply the remaining versions and park work, before opening any dispatchers.

use std::path::Path;

use rusqlite::{Transaction, TransactionBehavior};

use crate::{
    missions::{integration, lifecycle, merge, verify},
    worker_execution,
    workers::{chat, recovery},
};

// The standalone Verify and Merge crates mount Build, not the Host root.
// In test builds this is the same source mounted by that shared dependency.
#[cfg(not(test))]
mod shared;
#[cfg(test)]
use crate::builds::db as shared;
pub(crate) use shared::{
    Policy, activity, begin_immediate, codemode, contended, conversation_context,
    mission_permissions, open, plan,
};

/// Within a version, preserve the individual execute_batch calls. A failure
/// at any step rolls back every step (including earlier version writes).
const STEPS: &[(u32, &[&str])] = &[
    (3, &[include_str!("../../sql/migrations/003-agents.sql")]),
    (4, &[include_str!("../../sql/migrations/004-missions.sql")]),
    (
        5,
        &[include_str!("../../sql/migrations/005-delivery-gate.sql")],
    ),
    (6, &[include_str!("../../sql/migrations/006-specify.sql")]),
    (7, &[include_str!("../../sql/migrations/007-build.sql")]),
    (
        8,
        &[include_str!("../../sql/migrations/008-work-slices.sql")],
    ),
    (9, &[include_str!("../../sql/migrations/009-diffs.sql")]),
    (
        10,
        &[
            include_str!("../../sql/migrations/010a-lifecycle.sql"),
            worker_execution::SCHEMA,
            integration::SCHEMA,
            verify::SCHEMA,
            merge::SCHEMA,
            lifecycle::SCHEMA,
        ],
    ),
    (11, &[worker_execution::restricted::SCHEMA]),
    (
        12,
        &[include_str!("../../sql/migrations/012-selection.sql")],
    ),
    (13, &[chat::SCHEMA]),
    (14, &[recovery::SCHEMA]),
    (
        15,
        &[include_str!("../../sql/migrations/015-native-resume.sql")],
    ),
];

pub(crate) fn migrate_services(root: &Path) -> Result<(), String> {
    let apply = || -> rusqlite::Result<()> {
        let mut db = open(root.join("host.sqlite3"), Policy::ServiceStartup)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if !(2..=shared::CURRENT_VERSION).contains(&version) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        for &(next, parts) in STEPS {
            if version < next {
                for &sql in parts {
                    tx.execute_batch(sql)?;
                }
                tx.pragma_update(None, "user_version", next)?;
            }
        }
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-worker-user-controls.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-worker-handoffs.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-worker-model-dispatch.sql"
        ))?;
        tx.execute(
            "UPDATE worker_leader_notices SET state='uncertain' WHERE state='dispatching'",
            [],
        )?;
        // Feature tables are additive even on a current v15 database. Install
        // and validate them all before dispatch, or roll back the whole step.
        specify_references(&tx)?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-mission-permissions.sql"
        ))?;
        tx.prepare("SELECT mission_id,mode FROM mission_permission_modes")?;
        lifecycle::park(&tx)?;
        recover_preparations(&tx)?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-project-onboarding.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-workspace-recovery.sql"
        ))?;
        worker_execution::workspace::install(&tx)?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-assessment-continuity.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-build-recovery.sql"
        ))?;
        tx.execute_batch(include_str!("../../sql/migrations/startup-toolkits.sql"))?;
        tx.execute_batch(include_str!("../../sql/migrations/startup-chat-stream.sql"))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-toolkit-lifecycle.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-toolkit-live-actions.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-work-slice-takeovers.sql"
        ))?;
        tx.prepare("SELECT build_id,slice_id,project_id,attempt_id,prior_version,fenced_version,owner_kind,reason,state,summary,checks_json,result_commit FROM work_slice_takeovers")?;
        tx.prepare("SELECT operation_id,tool,arguments,outcome FROM toolkit_receipts")?;
        tx.prepare(
            "SELECT build_id,slice_id,action,round,replacements FROM toolkit_slice_changes",
        )?;
        tx.prepare("SELECT seq,turn_id,mission_id,build_id,round,source_operation,attempt_id,message,state,error_code FROM toolkit_leader_turns")?;
        tx.prepare("SELECT operation_id,attempt_id,report FROM toolkit_worker_reports")?;
        tx.prepare("SELECT operation_id,attempt_id,items FROM toolkit_worker_todos")?;
        tx.prepare("SELECT exploration_id,operation_id,mission_id,arguments,findings FROM toolkit_explorations")?;
        tx.execute_batch(include_str!("../../sql/migrations/startup-agent-roles.sql"))?;
        tx.prepare("SELECT role,selection_json FROM agent_role_preferences")?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-agent-enablement.sql"
        ))?;
        tx.prepare("SELECT agent_id FROM agents_disabled")?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-model-preferences.sql"
        ))?;
        tx.prepare("SELECT agent_id,document FROM agent_model_preferences")?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-managed-skills.sql"
        ))?;
        tx.prepare("SELECT run_id,selection_json FROM verify_reviewer_bindings")?;
        tx.execute_batch(verify::CHECK_SCHEMA)?;
        tx.prepare("SELECT run_id,receipt_json FROM verify_check_receipts")?;
        tx.execute_batch(verify::CHAT_SCHEMA)?;
        tx.prepare(
            "SELECT ordinal,run_id,sequence,request_id,text,seal,selection_json FROM verify_chat_messages",
        )?;
        tx.prepare("SELECT id,run_id,root_run_id,ordinal,prior_json FROM verify_chat_attempts")?;
        tx.execute_batch(worker_execution::native_resume::TIMEOUT_SCHEMA)?;
        tx.prepare("SELECT operation_id,clean_oid FROM worker_native_timeout_recoveries")?;
        tx.execute_batch(include_str!(
            "../../sql/migrations/startup-worker-activity.sql"
        ))?;
        tx.prepare("SELECT operation_id,started_ms,ended_ms FROM worker_activity_runs")?;
        tx.prepare("SELECT operation_id,ordinal,kind,path,status FROM worker_activity_tools")?;
        leader_adjustments(&tx)?;
        tx.prepare("SELECT turn_id,mission_id,conversation_id,request_id,build_id,revision,phase,round,version,review_id FROM leader_adjustment_messages")?;
        tx.prepare("SELECT turn_id,build_id,arguments,bindings,expected_version,state,published_round FROM leader_adjustments")?;
        tx.prepare("SELECT turn_id,slice_id FROM leader_adjustment_fences")?;
        tx.execute(
            "UPDATE lifecycle_state SET resume_required=1,version=version+1
              WHERE phase='build' AND resume_required=0 AND EXISTS(
                SELECT 1 FROM leader_adjustments j WHERE j.build_id=lifecycle_state.build_id
                  AND j.state='holding' AND j.expected_version=lifecycle_state.version)",
            [],
        )?;
        activity::install(&tx)?;
        codemode::install(&tx)?;
        conversation_context::install(&tx)?;
        // IF NOT EXISTS must not hide a table-name collision on upgrade.
        tx.prepare("SELECT request_id,proposal FROM toolkit_plan_decisions")?;
        tx.prepare("SELECT mission_id,revision,turn_id FROM toolkit_build_requests")?;
        tx.commit()
    };
    apply().map_err(|_| "Could not migrate Plan services".to_owned())
}

fn leader_adjustments(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    const SCHEMA: &str = include_str!("../../sql/migrations/startup-leader-adjustments.sql");
    tx.execute_batch(SCHEMA)?;
    let old: bool = tx.query_row(
        "SELECT instr(sql, ?1)=0 FROM sqlite_schema
         WHERE type='table' AND name='leader_adjustment_messages'",
        ["'in_review'"],
        |row| row.get(0),
    )?;
    if old {
        tx.execute_batch(
            "DROP INDEX leader_adjustment_one_hold;
             ALTER TABLE leader_adjustment_messages RENAME TO old_leader_adjustment_messages;
             ALTER TABLE leader_adjustments RENAME TO old_leader_adjustments;
             ALTER TABLE leader_adjustment_fences RENAME TO old_leader_adjustment_fences;",
        )?;
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(
            "INSERT INTO leader_adjustment_messages SELECT * FROM old_leader_adjustment_messages;
             INSERT INTO leader_adjustments SELECT * FROM old_leader_adjustments;
             INSERT INTO leader_adjustment_fences SELECT * FROM old_leader_adjustment_fences;
             DROP TABLE old_leader_adjustment_fences;
             DROP TABLE old_leader_adjustments;
             DROP TABLE old_leader_adjustment_messages;",
        )?;
    }
    Ok(())
}

fn specify_references(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    const DDL: &str = include_str!("../../sql/migrations/startup-specify-references.sql");
    tx.execute_batch(DDL)?;
    tx.prepare(
        "SELECT mission_id,revision,ordinal,reference_id,metadata_json,content,sha256
         FROM specify_revision_references",
    )?;
    // This additive table has one frozen definition. Also verify its keys,
    // CHECKs and cascading FK: a SELECT alone would accept a column-only impostor.
    // SQLite normalizes CREATE TABLE [IF NOT EXISTS] and drops the terminator.
    let stored: String = tx.query_row(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name='specify_revision_references'",
        [],
        |r| r.get(0),
    )?;
    fn shape(sql: &str) -> rusqlite::Result<String> {
        let (_, body) = sql.split_once('(').ok_or(rusqlite::Error::InvalidQuery)?;
        let mut body = body
            .trim_end_matches([';', '\n', '\r'])
            .to_ascii_lowercase();
        for separator in ['(', ')', ',', '='] {
            body = body.replace(separator, &format!(" {separator} "));
        }
        Ok(body.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
    }
    if shape(&stored)? != shape(DDL)? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}

fn recover_preparations(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    // A committed Leader intent may have reached ACP. Never replay it on startup.
    tx.execute(
        "UPDATE slice_generations SET state='interrupted',error_code='host_interrupted'
         WHERE state='planning'",
        [],
    )?;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_preparations' AND type='table')",
        [],
        |r| r.get(0),
    )?;
    tx.execute_batch(include_str!(
        "../../sql/migrations/startup-preparations.sql"
    ))?;
    if !exists {
        // Installing this feature must not replay every historical chat through the model.
        tx.execute(include_str!("../../sql/migrations/startup-skip.sql"), [])?;
    }
    tx.execute(
        "UPDATE mission_preparations SET state='failed' WHERE state='running'",
        [],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn review_adjustment_upgrade_preserves_receipts_and_fences() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE specify_turns(turn_id TEXT PRIMARY KEY);
             CREATE TABLE specify_operations(request_id TEXT PRIMARY KEY);
             CREATE TABLE mission_approvals(mission_id TEXT PRIMARY KEY);
             CREATE TABLE lifecycle_state(build_id TEXT PRIMARY KEY);
             INSERT INTO specify_turns VALUES('turn');
             INSERT INTO specify_operations VALUES('request');
             INSERT INTO mission_approvals VALUES('mission');
             INSERT INTO lifecycle_state VALUES('build');",
        )
        .unwrap();
        let previous = include_str!("../../sql/migrations/startup-leader-adjustments.sql")
            .replace(",'in_review'", "");
        db.execute_batch(&previous).unwrap();
        db.execute_batch(
            "INSERT INTO leader_adjustment_messages
                VALUES('turn','mission','conversation','request','build',1,'build',1,2,NULL);
             INSERT INTO leader_adjustments VALUES('turn','build','{}','{}',2,'holding',NULL);
             INSERT INTO leader_adjustment_fences VALUES('turn','slice');",
        )
        .unwrap();

        for _ in 0..2 {
            let tx = db.transaction().unwrap();
            leader_adjustments(&tx).unwrap();
            tx.commit().unwrap();
        }

        let receipt: (String, String, String) = db
            .query_row(
                "SELECT m.phase,a.state,f.slice_id FROM leader_adjustment_messages m
                 JOIN leader_adjustments a USING(turn_id) JOIN leader_adjustment_fences f USING(turn_id)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(receipt, ("build".into(), "holding".into(), "slice".into()));
        db.execute(
            "UPDATE leader_adjustment_messages SET phase='in_review'",
            [],
        )
        .unwrap();
        let violations: u32 = db
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(violations, 0);
    }
}
