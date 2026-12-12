//! The adapter's read-only observation is also the synchronous validation
//! view inside Agent transactions. Never launch a process from a catalog read.
use sakti_protocol::AgentCatalog;
use std::path::PathBuf;

use crate::catalog_view;

#[derive(Clone)]
pub(super) struct Discovery(pub(super) PathBuf);

impl Discovery {
    pub(super) fn catalog(&self) -> AgentCatalog {
        catalog_view::catalog(&self.0)
    }
}
