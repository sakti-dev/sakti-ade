//! Attempt-local Worker conversation. Execution owns every launch, run and completion.
mod http;
mod store;
mod wire;

pub(crate) use http::router;
#[allow(unused_imports)]
pub(crate) use store::toolkit_message_sqlx;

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

impl From<reylo::sqlx::Error> for Error {
    fn from(_: reylo::sqlx::Error) -> Self {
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
