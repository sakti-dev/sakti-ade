/// Shared wire target, re-exported as onboarding::recovery::Target in the Host.
/// Kept here so isolated role/service crates do not need a second HTTP router.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryTarget {
    pub scope: String,
    pub mission_id: String,
    pub attempt_id: String,
}
