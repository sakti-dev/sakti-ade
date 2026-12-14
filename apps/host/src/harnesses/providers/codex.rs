use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tokio::process::Command;
// Registry bridge only, never invoke the native interactive Codex CLI in its place.
// A read-only filesystem sandbox is not an empty tool set.
pub(super) fn prepare(c: &mut Command) {
    c.env("NO_COLOR", "1");
}

pub(crate) fn login_homes(root: &Path) -> PathBuf {
    root.join("harnesses/codex/login-homes")
}

// Called with the Host data lock, after owned process scopes are reaped.
pub(in super::super) fn clean_login_homes(root: &Path) -> io::Result<()> {
    let parent = login_homes(root);
    let canonical = match parent.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if canonical != parent {
        return Err(io::Error::other("invalid Codex login home"));
    }
    for item in fs::read_dir(&parent)? {
        let item = item?;
        let name = item.file_name();
        if name
            .to_str()
            .is_some_and(|name| uuid::Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name))
            && item.file_type()?.is_dir()
        {
            fs::remove_dir_all(item.path())?;
        }
    }
    Ok(())
}

pub(crate) struct Login {
    workspace: String,
    user: String,
    auth: Value,
}

impl Login {
    pub(crate) fn configured() -> Result<Self, E> {
        let directory = match std::env::var_os("CODEX_HOME") {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(std::env::var_os("HOME").ok_or(E::AuthRequired)?).join(".codex"),
        };
        if !directory.is_absolute() {
            return Err(E::AuthRequired);
        }
        Self::read(&directory.join("auth.json"))
    }

    pub(crate) fn read(path: &Path) -> Result<Self, E> {
        const LIMIT: u64 = 64 * 1024;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| E::AuthRequired)?;
        let metadata = file.metadata().map_err(|_| E::AuthRequired)?;
        // SAFETY: geteuid reads the current process identity.
        if !metadata.is_file()
            || metadata.mode() & 0o077 != 0
            || metadata.nlink() != 1
            || metadata.uid() != unsafe { libc::geteuid() }
        {
            return Err(E::AuthRequired);
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| E::AuthRequired)?;
        if bytes.len() as u64 > LIMIT {
            return Err(E::AuthRequired);
        }
        let auth: Value = serde_json::from_slice(&bytes).map_err(|_| E::AuthRequired)?;
        if auth["auth_mode"] != "chatgpt" || !auth["OPENAI_API_KEY"].is_null() {
            return Err(E::AuthRequired);
        }
        let tokens = &auth["tokens"];
        let claim = |field: &str| -> Result<Value, E> {
            let jwt = tokens[field].as_str().ok_or(E::AuthRequired)?;
            let payload = jwt.split('.').nth(1).ok_or(E::AuthRequired)?;
            let bytes = URL_SAFE_NO_PAD
                .decode(payload)
                .map_err(|_| E::AuthRequired)?;
            serde_json::from_slice(&bytes).map_err(|_| E::AuthRequired)
        };
        let id = claim("id_token")?;
        let access = claim("access_token")?;
        let identity = "https://api.openai.com/auth";
        let field = |field: &Value| {
            field
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or(E::AuthRequired)
        };
        let workspace = field(&tokens["account_id"])?;
        let user = field(&access[identity]["chatgpt_user_id"])?;
        if access[identity]["chatgpt_account_id"] != workspace
            || id[identity]["chatgpt_account_id"] != workspace
            || id[identity]["chatgpt_user_id"] != user
        {
            return Err(E::AuthRequired);
        }
        Ok(Self {
            workspace,
            user,
            auth: json!({"auth_mode":"chatgpt","last_refresh":auth["last_refresh"],
                "tokens":{"account_id":tokens["account_id"],"id_token":tokens["id_token"],
                    "access_token":tokens["access_token"],"refresh_token":""}}),
        })
    }

    pub(crate) fn install(&self, path: &Path) -> Result<(), E> {
        super::super::disk::json(path, &self.auth).map_err(|_| E::Unavailable)
    }

    pub(crate) fn account_matches(&self, response: &Value) -> bool {
        response["account"]["type"] == "chatgpt"
            && response["requiresOpenaiAuth"] == true
            && response["userId"] == self.user
            && (response["workspaceRouting"].is_null()
                || response["workspaceRouting"]["chatgptAccountId"] == self.workspace)
    }

    pub(crate) fn bind(&self, policy: [u8; 32]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"sakti.worker.codex.chatgpt.v1");
        hash.update(policy);
        hash.update(self.workspace.as_bytes());
        hash.update([0]);
        hash.update(self.user.as_bytes());
        hash.finalize().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_both_user_and_workspace() {
        let mut login = Login {
            workspace: "workspace-a".into(),
            user: "user-a".into(),
            auth: Value::Null,
        };
        let account = json!({"account":{"type":"chatgpt"},"requiresOpenaiAuth":true,
            "userId":"user-a","workspaceRouting":{"chatgptAccountId":"workspace-a"}});
        let first = login.bind([1; 32]);
        assert!(login.account_matches(&account));
        login.workspace = "workspace-b".into();
        assert!(!login.account_matches(&account));
        assert_ne!(login.bind([1; 32]), first);
        login.workspace = "workspace-a".into();
        login.user = "user-b".into();
        assert!(!login.account_matches(&account));
        assert_ne!(login.bind([1; 32]), first);
    }
}
