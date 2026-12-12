//! Read-only projections over the accepted graph and existing Worker journals.
//! In particular, reading an unmaterialized reservation must not reconcile it.
mod http;
mod store;
mod wire;

pub(crate) use http::router;

#[derive(Debug)]
enum Error {
    Invalid,
    MissingMission,
    MissingSlice,
    MissingAttempt,
    Store,
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Store
    }
}

type Result<T> = std::result::Result<T, Error>;

fn canonical(id: &str) -> bool {
    crate::work_slices::store::uuid(id).as_deref() == Some(id)
}
