//! Agent settings read preflight observations without starting a runtime.
use sakti_protocol::{AgentAvailability, AgentCatalog};
use std::path::PathBuf;

use super::{Fault, Outcome, read_only_policy};
use crate::catalog;

#[derive(Clone)]
pub(super) struct Discovery(pub(super) PathBuf);

impl Discovery {
    pub(super) async fn catalog(&self) -> Outcome<AgentCatalog> {
        let root = self.0.clone();
        tokio::task::spawn_blocking(move || catalog::catalog(&root))
            .await
            .map_err(|_| Fault::Store)
    }

    pub(super) async fn role_catalog(
        &self,
        disabled: Vec<String>,
    ) -> Outcome<(AgentCatalog, Vec<String>)> {
        let root = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let catalog = catalog::catalog(&root);
            let auth_required = catalog
                .agents
                .iter()
                .filter(|agent| {
                    agent.availability == AgentAvailability::Unavailable
                        && read_only_policy(&agent.agent_id)
                        && !disabled.contains(&agent.agent_id)
                        && catalog::requires_auth(&root, &agent.agent_id)
                })
                .map(|agent| agent.agent_id.clone())
                .collect();
            (catalog, auth_required)
        })
        .await
        .map_err(|_| Fault::Store)
    }
}
