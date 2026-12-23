#[cfg(test)]
const INSTALLED: &str = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='mission_permission_modes' AND type='table')";
const MODE: &str = "SELECT mode FROM mission_permission_modes WHERE mission_id=?";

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
