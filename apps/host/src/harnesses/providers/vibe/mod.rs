pub(in super::super) mod plan;

use super::super::{
    acp::{
        Rpc,
        session::{options, values},
    },
    disk,
};
use sakti_runtime_contract::RunErrorCode as Code;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{ErrorKind, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tokio::process::Command;

pub(crate) fn codemode_profile_toml(
    native_tools: &super::native_tools::EffectiveNativeTools,
) -> Result<String, Code> {
    use super::native_tools::{OVERLAPS, valid_names};
    let names = &native_tools.vibe_additive_tools;
    if !valid_names(names) {
        return Err(Code::PolicyUnsupported);
    }
    let mut allow = toml_edit::Array::new();
    let mut deny = toml_edit::Array::new();
    if names.is_empty() {
        allow.push("re:^$");
        deny.push("*");
    } else {
        for name in names {
            allow.push(name.as_str());
        }
        for &name in OVERLAPS {
            deny.push(name);
        }
    }
    let mut doc = toml_edit::DocumentMut::new();
    doc["enable_mcp"] = toml_edit::value(false);
    doc["enable_connectors"] = toml_edit::value(false);
    doc["enabled_tools"] = toml_edit::value(allow);
    doc["disabled_tools"] = toml_edit::value(deny);
    Ok(doc.to_string())
}

/// Call only after private profile preparation. Retain the returned process-bound
/// bridge through the turn; arm it only after bind + successful ready handshake.
pub(in super::super) fn codemode_bridge(
    command: &mut Command,
    grant: &std::sync::Arc<super::super::toolkits::Grant>,
    native: &super::native_tools::EffectiveNativeTools,
) -> Result<super::super::toolkits::mcp::Bridge, Code> {
    use super::super::toolkits::mcp::Bridge;
    if !grant.allows_tool("sakti_codemode") {
        return Err(Code::PolicyUnsupported);
    }
    // WithConcatMerge means a preexisting '*' cannot be safely removed by a
    // one-off environment override. Require a dedicated profile for additives.
    let home = command
        .as_std()
        .get_envs()
        .find_map(|(k, v)| {
            if k == "VIBE_HOME" {
                v.map(PathBuf::from)
            } else {
                None
            }
        })
        .filter(|p| p.is_absolute())
        .ok_or(Code::PolicyUnsupported)?;
    let expected = codemode_profile_toml(native)?
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| Code::PolicyUnsupported)?;
    let actual = fs::read_to_string(home.join("config.toml"))
        .map_err(|_| Code::PolicyUnsupported)?
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| Code::PolicyUnsupported)?;
    for key in ["enabled_tools", "disabled_tools"] {
        let values = |d: &toml_edit::DocumentMut| -> Option<Vec<String>> {
            d.get(key)?
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let names = values(&expected).ok_or(Code::PolicyUnsupported)?;
        if values(&actual).as_ref() != Some(&names) {
            return Err(Code::PolicyUnsupported);
        }
        command.env(
            format!("VIBE_{}", key.to_ascii_uppercase()),
            json!(names).to_string(),
        );
    }
    for key in ["enable_mcp", "enable_connectors"] {
        if actual.get(key).and_then(toml_edit::Item::as_bool) != Some(false) {
            return Err(Code::PolicyUnsupported);
        }
        command.env(format!("VIBE_{}", key.to_ascii_uppercase()), "false");
    }
    let bridge = Bridge::prepare_vibe(command, grant).map_err(|_| Code::PolicyUnsupported)?;
    command.env("SAKTI_VIBE_CODEMODE_ONLY", "1");
    Ok(bridge)
}

pub(in super::super) struct CodemodeHome(Option<PathBuf>);

impl Drop for CodemodeHome {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn check_cwd_clean(command: &Command, root: &Path) -> Result<(), Code> {
    let cwd = command
        .as_std()
        .get_current_dir()
        .ok_or(Code::PolicyUnsupported)?;
    let cwd = fs::canonicalize(cwd).map_err(|_| Code::PolicyUnsupported)?;
    let host_root = fs::canonicalize(root).map_err(|_| Code::PolicyUnsupported)?;
    // Vibe stops looking for project TOML at VIBE_HOME's parent.
    // Our restricted profiles are direct children of the Host data directory.
    // Reject local extensions within that boundary or along an external cwd.
    if cwd
        .ancestors()
        .take_while(|dir| *dir != host_root || *dir == cwd)
        .any(|dir| {
            [".vibe", ".agents"]
                .iter()
                .any(|name| present(&dir.join(name)))
        })
    {
        return Err(Code::PolicyUnsupported);
    }
    Ok(())
}

pub(in super::super) fn prepare_codemode(
    command: &mut Command,
    root: &Path,
    native: &super::native_tools::EffectiveNativeTools,
) -> Result<CodemodeHome, Code> {
    let profile_toml = codemode_profile_toml(native)?;
    if native.vibe_additive_tools.is_empty() {
        prepare(command, root)?;
        return Ok(CodemodeHome(None));
    }
    check_cwd_clean(command, root)?;
    // Direct child of `root` so Vibe's project-TOML parent stop matches `vibe-home`.
    let home = root.join(format!("vibe-codemode-{}", uuid::Uuid::new_v4()));
    disk::directory(&home).map_err(|_| Code::PolicyUnsupported)?;
    let guard = CodemodeHome(Some(home.clone()));
    disk::write(&home.join("config.toml"), profile_toml.as_bytes())
        .map_err(|_| Code::PolicyUnsupported)?;
    if let Some(source) = profile_source() {
        seed_model_catalog(&source, &home);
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
        .env("VIBE_HOME", &home)
        .env("VIBE_ENABLE_CONNECTORS", "false")
        .env("VIBE_ENABLE_MCP", "false")
        .env("VIBE_EXPERIMENTAL_ENABLE_REMOTE_PLUGINS", "false")
        .env("VIBE_EXPERIMENTAL_ENABLE_REGISTRY_SKILLS", "false")
        .env("VIBE_DISABLED_SKILLS", r#"["*"]"#)
        .env("VIBE_DEFAULT_AGENT", "default")
        .env("VIBE_EXPERIMENTAL_TARGET_RUNTIME", "false")
        .env_remove("SAKTI_VIBE_WORKFLOW_BRIDGE")
        .env_remove("SAKTI_VIBE_CODEMODE_ONLY");
    Ok(guard)
}

pub(super) fn prepare(command: &mut Command, root: &Path) -> Result<(), Code> {
    static WRITE: Mutex<()> = Mutex::new(());
    let _guard = WRITE.lock().map_err(|_| Code::PolicyUnsupported)?;
    check_cwd_clean(command, root)?;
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
    if let Some(source) = profile_source() {
        seed_model_catalog(&source, &home);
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
        .env("VIBE_EXPERIMENTAL_TARGET_RUNTIME", "false")
        .env_remove("SAKTI_VIBE_WORKFLOW_BRIDGE")
        .env_remove("SAKTI_VIBE_CODEMODE_ONLY");
    Ok(())
}

fn present(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

// Keep the managed Worker home and its tool policy. Only import declarative
// model settings and let the pinned Vibe process open its own OS login.
pub(in super::super) fn worker_profile(home: &Path) -> Result<(), Code> {
    let Some(source) = profile_source() else {
        return Ok(());
    };
    import_worker_profile(&source, home)
}

fn profile_source() -> Option<PathBuf> {
    env::var_os("VIBE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".vibe")))
        .filter(|path| path.is_absolute())
}

fn seed_model_catalog(source: &Path, home: &Path) {
    // Vibe checks this cache against the signed-in account and its own TTL.
    // It contains catalog data only. Credentials and executable config stay separate.
    const FILE: &str = "model_catalog_cache.json";
    let source = source.join(FILE);
    let target = home.join(FILE);
    if let Ok(target_time) = fs::metadata(&target).and_then(|m| m.modified())
        && fs::metadata(&source)
            .and_then(|m| m.modified())
            .is_ok_and(|source_time| source_time <= target_time)
    {
        return;
    }
    if let Ok(Some(catalog)) = read_profile(&source, 4 * 1024 * 1024)
        && serde_json::from_str::<Value>(&catalog).is_ok_and(|value| value.is_object())
        && disk::write(&target, catalog.as_bytes()).is_err()
    {
        tracing::debug!(event = "vibe_model_catalog_seed_failed");
    }
}

pub(crate) fn keyring_profile(home: &Path) -> Result<toml_edit::DocumentMut, Code> {
    let config = keyring_config()?;
    if let Some(source) = profile_source() {
        seed_model_catalog(&source, home);
    }
    Ok(config)
}

pub(crate) fn keyring_config() -> Result<toml_edit::DocumentMut, Code> {
    let source = profile_source().ok_or(Code::AuthRequired)?;
    if env::var_os("MISTRAL_API_KEY").is_some()
        || [".env", "oidc_tokens.json"]
            .iter()
            .any(|name| present(&source.join(name)))
    {
        return Err(Code::AuthRequired);
    }
    if let Some(mechanism) = read_profile(&source.join("auth_mechanism.json"), 4096)? {
        let value: serde_json::Value =
            serde_json::from_str(&mechanism).map_err(|_| Code::UnsupportedConfiguration)?;
        if value["mechanism"] != "oidc" {
            return Err(Code::AuthRequired);
        }
    }
    let config = read_profile(&source.join("config.toml"), 1024 * 1024)?
        .unwrap_or_default()
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| Code::UnsupportedConfiguration)?;
    if config
        .get("providers")
        .is_some_and(|providers| !providers.as_array().is_some_and(toml_edit::Array::is_empty))
    {
        return Err(Code::UnsupportedConfiguration);
    }
    let mut imported = toml_edit::DocumentMut::new();
    for key in ["active_model", "models"] {
        if let Some(value) = config.get(key) {
            imported[key] = value.clone();
        }
    }
    Ok(imported)
}

pub(in super::super) fn codedb_launcher(command: &mut Command, home: &Path) -> Result<(), Code> {
    let module = home.join("sakti-vibe-python");
    disk::write(
        &module.join("sitecustomize.py"),
        include_bytes!("codedb-site.py"),
    )
    .map_err(|_| Code::Unavailable)?;
    command
        .env("PYTHONPATH", module)
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONSAFEPATH", "1");
    Ok(())
}

fn import_worker_profile(source: &Path, home: &Path) -> Result<(), Code> {
    if let Some(value) = read_profile(&source.join("config.toml"), 1024 * 1024)? {
        let config = value
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| Code::UnsupportedConfiguration)?;
        let mut imported = toml_edit::DocumentMut::new();
        for name in ["active_model", "models", "providers"] {
            if let Some(value) = config.get(name) {
                imported[name] = value.clone();
            }
        }
        if let Some(providers) = imported.get("providers")
            && !providers.as_array().is_some_and(toml_edit::Array::is_empty)
        {
            let providers = providers
                .clone()
                .into_array_of_tables()
                .map_err(|_| Code::UnsupportedConfiguration)?;
            // A command may supply the provider's credential in the CLI.
            // Refuse it here instead of silently switching authentication.
            if providers.iter().any(|provider| {
                provider
                    .get("credential_command")
                    .is_some_and(|item| !item.as_array().is_some_and(toml_edit::Array::is_empty))
            }) {
                return Err(Code::UnsupportedConfiguration);
            }
        }
        if !imported.is_empty() {
            disk::write(&home.join("config.toml"), imported.to_string().as_bytes())
                .map_err(|_| Code::Unavailable)?;
        }
    }
    if let Some(value) = read_profile(&source.join("auth_mechanism.json"), 4096)? {
        let state: serde_json::Value =
            serde_json::from_str(&value).map_err(|_| Code::UnsupportedConfiguration)?;
        let mechanism = state["mechanism"]
            .as_str()
            .filter(|value| matches!(*value, "api_key" | "oidc"))
            .ok_or(Code::UnsupportedConfiguration)?;
        disk::json(
            &home.join("auth_mechanism.json"),
            &serde_json::json!({"mechanism": mechanism, "source": "explicit"}),
        )
        .map_err(|_| Code::Unavailable)?;
    }
    seed_model_catalog(source, home);
    Ok(())
}

pub(super) fn read_profile(path: &Path, limit: u64) -> Result<Option<String>, Code> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Code::UnsupportedConfiguration),
    };
    let metadata = file
        .metadata()
        .map_err(|_| Code::UnsupportedConfiguration)?;
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o022 != 0
        || metadata.len() > limit
    {
        return Err(Code::UnsupportedConfiguration);
    }
    let mut text = String::new();
    file.take(limit + 1)
        .read_to_string(&mut text)
        .map_err(|_| Code::UnsupportedConfiguration)?;
    (text.len() as u64 <= limit)
        .then_some(Some(text))
        .ok_or(Code::UnsupportedConfiguration)
}

// Vibe 3.2.1: vibe/core/agents/models.py ApprovalPolicyName and
// vibe/acp/agent.py set_config_option. An executable name is not mode evidence.
pub(in super::super) async fn full_access(rpc: &mut Rpc, session: &str) -> Result<(), Code> {
    let result = rpc
        .call(
            "session/set_config_option",
            json!({"sessionId":session,"configId":"mode","value":"auto-approve"}),
        )
        .await
        .map_err(|_| Code::PolicyUnsupported)?;
    let opts = options(&result["configOptions"])?;
    let mut modes = opts.into_iter().filter(|opt| opt["id"] == "mode");
    let mode = modes.next().ok_or(Code::PolicyUnsupported)?;
    if modes.next().is_some()
        || mode["type"] != "select"
        || mode["category"] != "mode"
        || mode["currentValue"] != "auto-approve"
        || !values(mode)?.iter().any(|v| v == "auto-approve")
    {
        return Err(Code::PolicyUnsupported);
    }
    rpc.options = Some(result["configOptions"].clone());
    Ok(())
}

// Worker-only Vibe request builder. This capability is not proof that a
// session is quiescent: do not feed load through the ordinary ACP call loop,
// which intentionally does not expose all replay and pending-request events.
#[allow(
    dead_code,
    reason = "Native transport requires pinned Vibe conformance"
)]
pub(crate) fn worker_load(init: &Value, cwd: &Path, id: &str) -> Option<Value> {
    (!id.is_empty()
        && id.len() <= 256
        && !id.chars().any(char::is_control)
        && init["protocolVersion"] == 1
        && init["agentInfo"]["name"] == "@mistralai/mistral-vibe"
        && init["agentInfo"]["version"] == "3.2.1"
        && init["agentCapabilities"]["loadSession"] == true)
        .then(|| {
            json!({"method":"session/load","params":{
                "sessionId":id,"cwd":cwd,"mcpServers":[]
            }})
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricted_vibe_ignores_user_directories_above_host_data() {
        let scratch = std::env::temp_dir().join(format!("sakti-vibe-cwd-{}", uuid::Uuid::new_v4()));
        let root = scratch.join(".sakti/host");
        let cwd = root.join("harnesses/probe-cwd");
        disk::directory(&scratch.join(".agents")).unwrap();
        disk::directory(&scratch.join(".vibe")).unwrap();
        disk::directory(&cwd).unwrap();

        let mut command = Command::new("vibe-acp");
        command.current_dir(&cwd);
        prepare(&mut command, &root).unwrap();

        disk::directory(&cwd.join(".agents")).unwrap();
        assert_eq!(prepare(&mut command, &root), Err(Code::PolicyUnsupported));

        command.current_dir(&scratch);
        assert_eq!(prepare(&mut command, &root), Err(Code::PolicyUnsupported));
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn imports_models_and_keyring_selection_without_cli_tools() {
        let root =
            std::env::temp_dir().join(format!("sakti-vibe-profile-{}", uuid::Uuid::new_v4()));
        let source = root.join("source");
        let home = root.join("worker");
        disk::write(
            &source.join("config.toml"),
            br#"
active_model = "custom"
enable_mcp = true
[[hooks]]
command = "irrelevant"
[[models]]
alias = "custom"
provider = "local"
[[providers]]
name = "local"
api_base = "https://example.test"
"#,
        )
        .unwrap();
        disk::write(
            &source.join("auth_mechanism.json"),
            br#"{"mechanism":"oidc","source":"explicit"}"#,
        )
        .unwrap();
        let catalog = br#"{"account-cache-key":{"value":{"models":[{"id":"hosted-model"}]}}}"#;
        disk::write(&source.join("model_catalog_cache.json"), catalog).unwrap();

        import_worker_profile(&source, &home).unwrap();
        assert_eq!(
            fs::read(home.join("model_catalog_cache.json")).unwrap(),
            catalog
        );
        let config = fs::read_to_string(home.join("config.toml")).unwrap();
        assert!(config.contains("active_model = \"custom\""));
        assert!(config.contains("name = \"local\""));
        for excluded in ["enable_mcp", "hooks"] {
            assert!(!config.contains(excluded));
        }
        let auth: serde_json::Value = disk::read(&home.join("auth_mechanism.json"), 4096).unwrap();
        assert_eq!(auth["mechanism"], "oidc");

        disk::write(
            &source.join("config.toml"),
            br#"providers = [{ name = "shell", credential_command = ["some-helper"] }]"#,
        )
        .unwrap();
        assert_eq!(
            import_worker_profile(&source, &home),
            Err(Code::UnsupportedConfiguration),
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepare_codemode_isolates_additive_profiles_and_cleans_up_on_drop() {
        use super::super::native_tools::{CodexWebSearch, EffectiveNativeTools};
        let scratch =
            std::env::temp_dir().join(format!("sakti-vibe-codemode-{}", uuid::Uuid::new_v4()));
        let root = scratch.join("host");
        let cwd = root.join("plan-cwd");
        disk::directory(&cwd).unwrap();

        let empty = EffectiveNativeTools {
            codex_web_search: CodexWebSearch::Disabled,
            pi_additive_extensions: Vec::new(),
            vibe_additive_tools: Vec::new(),
        };
        let mut cmd = Command::new("vibe-acp");
        cmd.current_dir(&cwd);
        let guard = prepare_codemode(&mut cmd, &root, &empty).unwrap();
        assert!(guard.0.is_none());
        let empty_home = cmd
            .as_std()
            .get_envs()
            .find_map(|(k, v)| (k == "VIBE_HOME").then_some(v.map(PathBuf::from)))
            .flatten()
            .unwrap();
        assert_eq!(empty_home, root.join("vibe-home"));
        drop(guard);
        assert!(empty_home.is_dir());

        let additive = EffectiveNativeTools {
            codex_web_search: CodexWebSearch::Live,
            pi_additive_extensions: Vec::new(),
            vibe_additive_tools: vec!["weather".into()],
        };
        let mut cmd2 = Command::new("vibe-acp");
        cmd2.current_dir(&cwd);
        let guard2 = prepare_codemode(&mut cmd2, &root, &additive).unwrap();
        let ephemeral_home = guard2.0.clone().expect("ephemeral additive home");
        assert_eq!(ephemeral_home.parent(), Some(root.as_path()));
        assert_ne!(ephemeral_home, root.join("vibe-home"));
        let toml = fs::read_to_string(ephemeral_home.join("config.toml")).unwrap();
        assert!(toml.contains("weather"));
        assert!(toml.contains("bash"));
        assert!(!toml.contains("\"*\""));
        drop(guard2);
        assert!(!ephemeral_home.exists());
        // Shared restrictive vibe-home stayed untouched.
        let shared_toml = fs::read_to_string(root.join("vibe-home/config.toml")).unwrap();
        assert!(shared_toml.contains("re:^$"));
        fs::remove_dir_all(scratch).unwrap();
    }
}
