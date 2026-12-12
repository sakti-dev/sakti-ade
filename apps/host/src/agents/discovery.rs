use sakti_protocol::AgentCatalog;
use std::{
    env,
    path::{Path, PathBuf},
};
#[path = "../harnesses/catalog_view.rs"]
mod catalog_view;

#[derive(Clone)]
pub(super) struct Discovery {
    pub(super) vibe: PathBuf,
    // Preserve the existing injection seam. Entry zero is the private Host root;
    // no executable is ever inferred from a PATH hit.
    pub(super) search: Vec<PathBuf>,
}
impl Discovery {
    pub(super) fn from_env(root: &Path) -> Self {
        let vibe = env::var_os("SAKTI_VIBE_ACP_BIN").map_or_else(
            || root.join("harnesses/mistral-vibe/3.2.1/.venv/bin/vibe-acp"),
            PathBuf::from,
        );
        Self {
            vibe,
            search: vec![root.to_owned()],
        }
    }
    pub(super) fn catalog(&self) -> AgentCatalog {
        catalog_view::catalog(self.search.first().map_or(
            Path::new("/nonexistent/sakti-private-root"),
            PathBuf::as_path,
        ))
    }
}
