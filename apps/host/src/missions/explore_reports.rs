//! Resolve Captain evidence before handing it to a Mission.
use reylo::sqlx::{self, SqliteConnection};

pub(crate) async fn completed_attempt(
    db: &mut SqliteConnection,
    worker: &str,
    projects: &[&str],
) -> sqlx::Result<Option<String>> {
    let projects = serde_json::json!(projects).to_string();
    sqlx::query_scalar(
        "SELECT t.attempt_id FROM subagent_runs r
         JOIN subagent_assignments a ON a.child_id=r.id
         JOIN subagent_attempts t ON t.attempt_id=a.current_attempt AND t.child_id=r.id
         WHERE r.id=?1 AND r.parent_scope='plan' AND a.parent_conversation='captain'
           AND r.preset='explore' AND r.status='completed' AND t.state='completed'
           AND a.cancelled=0
           AND (length(trim(t.final_report))>0 OR length(trim(t.reply))>0)
           AND json_type(a.mounts)='array' AND json_array_length(a.mounts)>0
           AND NOT EXISTS (
               SELECT 1 FROM json_each(a.mounts) mount
               WHERE NOT EXISTS (
                   SELECT 1 FROM json_each(?2) project
                   WHERE project.value=json_extract(mount.value,'$.project_id')
               )
           )
           AND coalesce(json_array_length(r.arguments,'$.paths'),0)=0",
    )
    .bind(worker)
    .bind(projects)
    .fetch_optional(db)
    .await
}
