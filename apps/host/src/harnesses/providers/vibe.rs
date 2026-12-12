use super::super::disk;
use sakti_runtime_contract::RunErrorCode as Code;
use std::{fs, path::Path, sync::Mutex};
use tokio::process::Command;

pub(super) fn prepare(command: &mut Command, root: &Path) -> Result<(), Code> {
    static WRITE: Mutex<()> = Mutex::new(());
    let _guard = WRITE.lock().map_err(|_| Code::PolicyUnsupported)?;
    let home = root.join("vibe-home");
    disk::directory(&home).map_err(|_| Code::PolicyUnsupported)?;
    let path = home.join("config.toml");
    let old = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= 1024 * 1024 => {
            fs::read_to_string(&path).map_err(|_| Code::PolicyUnsupported)?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        _ => return Err(Code::PolicyUnsupported),
    };
    let mut config = old
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| Code::PolicyUnsupported)?;
    for (name, pattern) in [("enabled_tools", "re:^$"), ("disabled_tools", "*")] {
        let mut a = toml_edit::Array::new();
        a.push(pattern);
        config[name] = toml_edit::value(a);
    }
    for x in ["enable_connectors", "enable_mcp"] {
        config[x] = toml_edit::value(false);
    }
    // Do not accept user-configured extensions, hook directories or custom tools for this profile.
    for key in [
        "hooks",
        "plugins",
        "tool_paths",
        "mcp_servers",
        "enabled_plugins",
    ] {
        if let Some(v) = config.get(key)
            && !(v.as_array().is_some_and(|a| a.is_empty())
                || v.as_table().is_some_and(|t| t.is_empty()))
        {
            return Err(Code::PolicyUnsupported);
        }
    }
    for p in ["hooks", "plugins", "hooks.toml", "tools"] {
        if home.join(p).exists() {
            return Err(Code::PolicyUnsupported);
        }
    }
    let new = config.to_string();
    if new != old {
        disk::write(&path, new.as_bytes()).map_err(|_| Code::PolicyUnsupported)?;
    }
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("VIBE_")
        {
            command.env_remove(k);
        }
    }
    command
        .env("VIBE_HOME", home)
        .env("VIBE_ENABLED_TOOLS", r#"["re:^$"]"#)
        .env("VIBE_DISABLED_TOOLS", r#"["*"]"#)
        .env("VIBE_ENABLE_CONNECTORS", "false")
        .env("VIBE_ENABLE_MCP", "false");
    Ok(())
}
