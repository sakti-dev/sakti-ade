//! Attempt-local Worker conversation. Execution owns every launch, run and completion.
mod http;
mod store;
mod wire;

pub(crate) use http::router;
#[cfg_attr(test, allow(unused_imports))]
pub(crate) use store::toolkit_message;
pub(crate) const SCHEMA: &str = include_str!("../../../sql/migrations/013-chat.sql");

enum Error {
    Invalid,
    MissingMission,
    MissingSlice,
    MissingAttempt,
    Stale,
    Closed,
    Full,
    Conflict,
    UnsupportedModel,
    SwitchBlocked,
    Store,
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Store
    }
}

type Result<T> = std::result::Result<T, Error>;

const MAX_SAFE: u64 = 9_007_199_254_740_991;

fn canonical(id: &str) -> bool {
    crate::work_slices::store::uuid(id).as_deref() == Some(id)
}

fn valid_text(text: &str) -> bool {
    (1..=8192).contains(&text.len()) && !text.trim().is_empty() && !text.contains('\0')
}
