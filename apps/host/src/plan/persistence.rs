#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the standalone Captain integration fixtures use this setup"
)]
pub(crate) async fn create_fixture_sqlx(
    db: &mut reylo::sqlx::SqliteConnection,
) -> reylo::sqlx::Result<()> {
    use reylo::sqlx;
    sqlx::raw_sql(concat!(
        include_str!("../../tests/fixtures/schema/plan.sql"),
        include_str!("../../tests/fixtures/schema/index.sql"),
        include_str!("../../tests/fixtures/schema/explorations.sql"),
        include_str!("../../tests/fixtures/schema/drop-scope.sql"),
        include_str!("../../tests/fixtures/schema/plan-answer-selections.sql"),
        include_str!("../../tests/fixtures/schema/plan-explicit-selection.sql"),
        include_str!("../../tests/fixtures/schema/plan-native.sql"),
        "CREATE TABLE plan_index_failures(
            request_id TEXT PRIMARY KEY NOT NULL REFERENCES plan_turns(request_id)
        );",
    ))
    .execute(&mut *db)
    .await?;
    sqlx::query("INSERT OR IGNORE INTO captain_identity VALUES (1,?)")
        .bind(uuid::Uuid::new_v4().to_string())
        .execute(db)
        .await?;
    Ok(())
}

/// Shared wire target, re-exported as onboarding::recovery::Target in the Host.
/// Kept here so isolated role/service crates do not need a second HTTP router.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryTarget {
    pub scope: String,
    pub mission_id: String,
    pub attempt_id: String,
}
