use super::super::disk;
use sakti_runtime_contract::RunErrorCode as Code;
use std::{fs, path::Path, sync::Mutex};
use tokio::process::Command;

pub(super) fn prepare(command: &mut Command, root: &Path) -> Result<(), Code> {
    static WRITE: Mutex<()> = Mutex::new(());
    let _guard = WRITE.lock().map_err(|_| Code::PolicyUnsupported)?;
    // Vibe v3.2.1, vibe/core/config/default_orchestrator.py: project overrides
    // user; VIBE_* overrides both. Never enter a project with local extensions.
    let cwd = command
        .as_std()
        .get_current_dir()
        .ok_or(Code::PolicyUnsupported)?;
    if cwd.ancestors().any(|dir| {
        [".vibe", ".agents"]
            .iter()
            .any(|name| present(&dir.join(name)))
    }) {
        return Err(Code::PolicyUnsupported);
    }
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
    // v3.2.1 vibe/core/config/vibe_schema.py:970-993 declares disabled_tools
    // WithConcatMerge; the session's own disabled_tools (acp/agent.py:764)
    // cannot remove '*'. core/tools/manager.py:157-172 applies that denial
    // last, after MCP, connector and allowlist filters. Also pin an allowlist
    // that fullmatches no tool name (core/utils/matching.py:15-32).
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
        "connectors",
        "agent_paths",
        "skill_paths",
        "enabled_agents",
        "enabled_skills",
    ] {
        if let Some(v) = config.get(key)
            && !(v.as_array().is_some_and(|a| a.is_empty())
                || v.as_table().is_some_and(|t| t.is_empty()))
        {
            return Err(Code::PolicyUnsupported);
        }
    }
    if config
        .get("default_agent")
        .is_some_and(|v| v.as_str() != Some("default"))
    {
        return Err(Code::PolicyUnsupported);
    }
    for p in [
        "hooks",
        "plugins",
        "hooks.toml",
        "tools",
        "agents",
        "skills",
    ] {
        if present(&home.join(p)) {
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
        .env("VIBE_ENABLE_MCP", "false")
        .env("VIBE_EXPERIMENTAL_ENABLE_REMOTE_PLUGINS", "false")
        .env("VIBE_EXPERIMENTAL_ENABLE_REGISTRY_SKILLS", "false")
        .env("VIBE_DISABLED_SKILLS", r#"["*"]"#)
        .env("VIBE_DEFAULT_AGENT", "default")
        .env("VIBE_EXPERIMENTAL_TARGET_RUNTIME", "false");
    Ok(())
}

fn present(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}
