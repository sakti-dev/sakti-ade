#[cfg(test)]
const INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_permission_modes' AND type='table')";
const MODE: &str = "SELECT mode FROM mission_permission_modes WHERE mission_id=?";

pub(crate) async fn effective_mode_sqlx(
    db: &mut reylo::sqlx::SqliteConnection,
    mission: &str,
) -> reylo::sqlx::Result<Option<String>> {
    use reylo::sqlx;
    #[cfg(test)]
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_permission_overrides')",
    )
    .fetch_one(&mut *db)
    .await?
    {
        return initial_mode_sqlx(db, mission).await;
    }
    let override_mode =
        sqlx::query_scalar("SELECT mode FROM mission_permission_overrides WHERE mission_id=?")
            .bind(mission)
            .fetch_optional(&mut *db)
            .await?;
    match override_mode {
        Some(mode) => Ok(Some(mode)),
        None => initial_mode_sqlx(db, mission).await,
    }
}

#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "Standalone fixtures mount only individual services"
    )
)]
pub(crate) async fn initial_mode_sqlx(
    db: &mut reylo::sqlx::SqliteConnection,
    mission: &str,
) -> reylo::sqlx::Result<Option<String>> {
    use reylo::sqlx;
    #[cfg(test)]
    if !sqlx::query_scalar::<_, bool>(INSTALLED)
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(None);
    }
    sqlx::query_scalar(MODE)
        .bind(mission)
        .fetch_optional(db)
        .await
}
