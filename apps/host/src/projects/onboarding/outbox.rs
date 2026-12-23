//! Durable handoff from completed onboarding to Captain.
use reylo::sqlx::{self, SqliteConnection};
use serde_json::Value;

#[rustfmt::skip]
#[allow(dead_code, reason = "Reylo generates additional query methods")]
#[allow(clippy::clone_on_copy, reason = "Reylo 0.13 clones borrowed query parameters")]
#[path = "outbox_queries.rs"]
mod queries;

fn integer(value: u64) -> sqlx::Result<i64> {
    i64::try_from(value).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

pub(crate) struct OnboardingNotification {
    pub(crate) notification_id: String,
    pub(crate) project_id: String,
    pub(crate) project_name: String,
    pub(crate) root_path: String,
    pub(crate) branch: String,
    pub(crate) commit_oid: String,
    pub(crate) summary: String,
    pub(crate) captain_handoff: String,
    pub(crate) changed_files: Vec<Value>,
    pub(crate) scripts: Vec<Value>,
    pub(crate) workflow_skills: Vec<Value>,
    pub(crate) created_ms: u64,
}

pub(crate) async fn insert_onboarding_notification_sqlx(
    db: &mut SqliteConnection,
    n: &OnboardingNotification,
) -> sqlx::Result<()> {
    let encode = |v: &[Value]| {
        serde_json::to_string(v).map_err(|error| sqlx::Error::Encode(Box::new(error)))
    };
    queries::insert::Query {
        notification_id: &n.notification_id,
        project_id: &n.project_id,
        project_name: &n.project_name,
        root_path: &n.root_path,
        branch: &n.branch,
        commit_oid: &n.commit_oid,
        summary: &n.summary,
        captain_handoff: &n.captain_handoff,
        changed_files_json: &encode(&n.changed_files)?,
        scripts_json: &encode(&n.scripts)?,
        workflow_skills_json: &encode(&n.workflow_skills)?,
        created_ms: integer(n.created_ms)?,
    }
    .run(db)
    .await?;
    Ok(())
}

pub(crate) async fn list_undelivered_onboarding_notifications_sqlx(
    db: &mut SqliteConnection,
) -> sqlx::Result<Vec<OnboardingNotification>> {
    let decode =
        |raw: &str| serde_json::from_str(raw).map_err(|error| sqlx::Error::Decode(Box::new(error)));
    queries::pending::Query
        .run(db)
        .await?
        .into_iter()
        .map(|row| {
            Ok(OnboardingNotification {
                notification_id: row.notification_id,
                project_id: row.project_id,
                project_name: row.project_name,
                root_path: row.root_path,
                branch: row.branch,
                commit_oid: row.commit_oid,
                summary: row.summary,
                captain_handoff: row.captain_handoff,
                changed_files: decode(&row.changed_files_json)?,
                scripts: decode(&row.scripts_json)?,
                workflow_skills: decode(&row.workflow_skills_json)?,
                created_ms: u64::try_from(row.created_ms)
                    .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
            })
        })
        .collect()
}

/// Mark only the items actually injected, in the caller's acceptance transaction.
pub(crate) async fn mark_onboarding_notifications_delivered_sqlx(
    db: &mut SqliteConnection,
    ids: &[String],
    now_ms: u64,
) -> sqlx::Result<()> {
    let now_ms = integer(now_ms)?;
    for id in ids {
        queries::acknowledge::Query {
            notification_id: id,
            delivered_ms: now_ms,
        }
        .run(&mut *db)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reylo::sqlx::Connection as _;
    use serde_json::json;

    #[tokio::test]
    async fn onboarding_handoff_is_bounded_and_delivered_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = super::super::connect_sqlite(
            &dir.path().join("host.sqlite3"),
            super::super::Policy::ServiceStartup,
        )
        .await
        .unwrap();
        super::super::migrate::prepare(&dir.path().join("host.sqlite3"))
            .await
            .unwrap();
        let mut n = OnboardingNotification {
            notification_id: "n".into(),
            project_id: "p".into(),
            project_name: "Project".into(),
            root_path: "/repo".into(),
            branch: "main".into(),
            commit_oid: "a".repeat(40),
            summary: "ready".into(),
            captain_handoff: "é".repeat(8192),
            changed_files: vec![json!("README")],
            scripts: vec![json!({"name":"test"})],
            workflow_skills: vec![json!("review")],
            created_ms: 5,
        };
        insert_onboarding_notification_sqlx(&mut db, &n)
            .await
            .unwrap();
        n.notification_id = "oversize".into();
        n.captain_handoff.push('x');
        assert!(
            insert_onboarding_notification_sqlx(&mut db, &n)
                .await
                .is_err()
        );
        let seen = list_undelivered_onboarding_notifications_sqlx(&mut db)
            .await
            .unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].captain_handoff.len(), 16_384);
        assert_eq!(seen[0].changed_files, n.changed_files);
        assert_eq!(seen[0].scripts, n.scripts);
        assert_eq!(seen[0].workflow_skills, n.workflow_skills);
        let mut tx = db.begin().await.unwrap();
        mark_onboarding_notifications_delivered_sqlx(&mut tx, &["n".into()], 3)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(
            list_undelivered_onboarding_notifications_sqlx(&mut db)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
