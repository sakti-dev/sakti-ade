//! Bootstrap the Blood Host SQLite database file and invoke Blood's pure
//! `sakti_iroh_prepare_db` (`sql.migrate` + `WAL`) export.
//!
//! No Reylo or sqlx dependency lives in the Iroh host executable anymore;
//! Blood owns the schema, migrations, and WAL configuration end-to-end.

use std::{fs::OpenOptions, io, path::Path, sync::Arc};

use anyhow::{Result, anyhow, ensure};
use libloading::Library;

/// Ensures `path` exists with private permissions (`0600`) and delegates schema
/// migration + WAL setup to `libhost_blood.so`'s `sakti_iroh_prepare_db`.
pub(crate) fn prepare_database(library: &Arc<Library>, path: &Path) -> Result<()> {
    ensure_database_file(path)?;
    type PrepareDb = unsafe extern "C" fn() -> i32;
    let prepare = unsafe { library.get::<PrepareDb>(b"sakti_iroh_prepare_db") }
        .map_err(|error| anyhow!("Blood library is missing sakti_iroh_prepare_db: {error}"))?;
    let rc = crate::with_blood_thread(library, || unsafe { prepare() })?;
    ensure!(
        rc == 0,
        "Blood Host database bootstrap failed (code {rc}); check SAKTI_BLOOD_MIGRATIONS_DIR"
    );
    Ok(())
}

fn ensure_database_file(path: &Path) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(anyhow!("Could not create Host database file: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn ensure_database_file_creates_private_file_and_is_idempotent() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("sakti-blood-db-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("host.sqlite3");

        ensure_database_file(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // Second call succeeds without truncating existing contents.
        std::fs::write(&path, b"keep").unwrap();
        ensure_database_file(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
