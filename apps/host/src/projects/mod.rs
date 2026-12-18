pub(crate) mod git;
pub(crate) mod repository;
#[allow(
    dead_code,
    reason = "Standalone Project fixtures do not expose configured scripts"
)]
pub(crate) mod settings;
#[path = "../skills/access.rs"]
pub(crate) mod skill_access;
#[path = "../skills/inventory.rs"]
pub(crate) mod skill_inventory;
pub(crate) mod workflow_skills;

use std::path::PathBuf;

use sakti_protocol::ProjectHttpErrorCode as Error;

/// Validated private registration data. The common directory is never a wire identifier.
pub(crate) struct Registration {
    pub name: String,
    pub root: String,
    pub common: String,
}

pub(crate) async fn resolve(path: String) -> Result<Registration, Error> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err(Error::InvalidRequest);
    }
    tokio::task::spawn_blocking(move || {
        let checkout = git::checkout(&path).map_err(|_| Error::InvalidCheckout)?;
        let name = checkout
            .root
            .file_name()
            .unwrap_or_else(|| checkout.root.as_os_str())
            .to_str()
            .ok_or(Error::InvalidCheckout)?
            .to_owned();
        Ok(Registration {
            name,
            root: checkout
                .root
                .into_os_string()
                .into_string()
                .map_err(|_| Error::InvalidCheckout)?,
            common: checkout
                .common_dir
                .into_os_string()
                .into_string()
                .map_err(|_| Error::InvalidCheckout)?,
        })
    })
    .await
    .map_err(|_| Error::InvalidCheckout)?
}
