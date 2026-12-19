//! Codex Workers speak app-server directly. Workers using a configured login
//! prefer the installed CLI and can use the verified managed runtime.
use crate::{
    harnesses::{
        Harnesses,
        worker_rpc::{self as rpc, CodexLogin, NativeSpec, Rpc, Spec, client, token},
    },
    worker_execution::{
        WorkerPort, WorkerRun,
        native_resume::{Verified, codex as resume, evidence},
    },
    worker_runtime_contract::{Enforcement, ProviderCapability},
};
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const OPTION: &str = "reasoning_effort";

const SPEC: Spec = Spec {
    id: "codex",
    version: "2.14.0",
    option: OPTION,
    enforcement: Enforcement::Native,
    locate,
    credential: "OPENAI_API_KEY",
    configure: |cmd, home, key| {
        let private = home.join(".codex");
        fs::create_dir(&private).map_err(|_| E::Unavailable)?;
        cmd.arg("app-server").env("CODEX_HOME", &private);
        // The app-server does not use CLI environment login. No interactive auth,
        // account database, user profile, or provider session is imported.
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(private.join("auth.json"))
            .map_err(|_| E::AuthRequired)?;
        out.write_all(json!({"OPENAI_API_KEY":key}).to_string().as_bytes())
            .map_err(|_| E::AuthRequired)?;
        Ok(())
    },
    exchange: |wire, run, prompt| Box::pin(turn(wire, run, prompt, None)),
};

const NATIVE: NativeSpec = NativeSpec {
    base: &SPEC,
    configure: |cmd, home, key, store| {
        (SPEC.configure)(cmd, home, key)?;
        // Only the rollout tree survives. Auth, state DB, history, caches
        // and config belong to this disposable CODEX_HOME, never the store.
        std::os::unix::fs::symlink(store, home.join(".codex/sessions"))
            .map_err(|_| E::PolicyUnsupported)
    },
    exchange: |wire, run, prompt, store| Box::pin(turn(wire, run, prompt, Some(store))),
};

pub(crate) fn native_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    rpc::native_port(harnesses, &NATIVE, store)
}

pub(crate) fn native_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    rpc::native_verified(harnesses, run, &SPEC)
}

const LOGIN: NativeSpec = NativeSpec {
    base: &SPEC,
    configure: |cmd, home, _, store| {
        let private = home.join(".codex");
        CodexLogin::configured()?.install(&private.join("auth.json"))?;
        cmd.arg("app-server")
            .args([
                "-c",
                "cli_auth_credentials_store=\"file\"",
                "-c",
                "features.goals=false",
            ])
            .env("CODEX_HOME", &private);
        std::os::unix::fs::symlink(store, private.join("sessions"))
            .map_err(|_| E::PolicyUnsupported)
    },
    exchange: |wire, run, prompt, store| Box::pin(turn(wire, run, prompt, Some(store))),
};

pub(crate) fn login_verified(harnesses: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    rpc::codex_login_verified(harnesses, run, &SPEC)
}

pub(crate) fn login_port(harnesses: Harnesses, store: PathBuf) -> WorkerPort {
    rpc::codex_login_port(harnesses, &LOGIN, store)
}

pub(crate) fn capabilities(harnesses: &Harnesses) -> ProviderCapability {
    rpc::describe(harnesses, &SPEC)
}

pub(crate) fn managed(harnesses: Harnesses) -> WorkerPort {
    rpc::port(harnesses, &SPEC)
}

// The registry version stays stable for existing receipt/status callers.
// Active::checked validates the independently pinned native distribution.
fn locate(dir: &Path, entry: &Path, receipt: &Value) -> Option<PathBuf> {
    rpc::locate_codex(dir, entry, receipt, SPEC.version)
}

fn id(value: &Value) -> Result<&str, E> {
    value.as_str().filter(|s| token(s)).ok_or(E::Protocol)
}

async fn turn(
    wire: &mut Rpc<'_>,
    run: &WorkerRun,
    mut prompt: String,
    store: Option<&Path>,
) -> Result<(), E> {
    let mut restore = match store {
        Some(dir) => wire.native_open(run, dir).await?,
        None => None,
    };
    let c = &run.selection.configuration;
    let effort = c.options.get(OPTION);
    let home = wire.home.join(".codex");
    let login = if wire.configured_codex() {
        Some(CodexLogin::read(&home.join("auth.json"))?)
    } else {
        None
    };
    let owner = login
        .as_ref()
        .map_or(client::Owner::Slot, CodexLogin::owner);
    let mut client = client::Client::new(owner, false);
    let init = client.initialize(&mut wire.codex_io(), &home).await?;
    if login.is_some() {
        wire.confirm_codex_runtime(run, &init["userAgent"]).await?;
    }
    let mut config = json!({"mcp_servers":wire.codex_mcp()});
    if let Some(value) = effort {
        config["model_reasoning_effort"] = json!(value);
    }
    if let Some(dir) = store {
        if login.is_some()
            && let Some(id) = restore.as_deref()
            && !evidence::session(run, dir, id)
        {
            // Never reconstruct a configured account from a missing rollout.
            return Err(E::PolicyUnsupported);
        }
        restore = wire.resolve(run, dir, restore).await?;
    }
    let opening = if let Some(id) = restore.as_deref() {
        let mut params = resume::restore(run, id).ok_or(E::PolicyUnsupported)?["params"].take();
        params["config"] = config.clone();
        params
    } else {
        json!({
            "cwd":run.cwd,"model":c.model,"modelProvider":"openai","ephemeral":store.is_none(),
            "approvalPolicy":"never","approvalsReviewer":"user","sandbox":"danger-full-access",
            "config":config.clone()
        })
    };
    let custom_model = c.model.as_deref().is_some_and(|model| {
        crate::agents::model_preferences::is_custom_at(&run.data_root, "codex", model)
    });
    let opened = client
        .open(
            &mut wire.codex_io(),
            opening,
            restore.is_some(),
            custom_model,
        )
        .await?;
    if config["mcp_servers"].get("sakti").is_some() {
        client.mcp_ready(&mut wire.codex_io()).await?;
    }
    let tid = id(&opened["thread"]["id"])?;
    let selected = id(&opened["model"])?;
    if let Some(dir) = store {
        let thread = &opened["thread"];
        let awaiting_rollout = login.is_some()
            && restore.is_none()
            && evidence::missing(run, dir, tid)
            && std::fs::read_link(wire.home.join(".codex/sessions")).is_ok_and(|path| path == dir);
        if !resume::idle(thread, run, restore.as_deref().unwrap_or(tid))
            || thread["ephemeral"] != false
            || thread["modelProvider"] != "openai"
            || !(awaiting_rollout
                || evidence::codex_path(run, dir, wire.home, tid, &thread["path"]))
        {
            return Err(E::PolicyUnsupported);
        }
        if restore.is_some() {
            client.history(&mut wire.codex_io(), tid).await?;
        }
        let policy = evidence::policy(run, selected, opened["reasoningEffort"].as_str())
            .map(|policy| login.as_ref().map_or(policy, |auth| auth.bind(policy)));
        prompt = wire.prompt(run, dir, tid, policy, prompt).await?;
    }
    run.record_context(&prompt, Some(selected)).await;
    let outcome = wire.codex_dispatch(&mut client, &run.cwd, json!({
        "threadId":tid,"cwd":run.cwd,"model":selected,"effort":opened["reasoningEffort"],
        "approvalPolicy":"never","approvalsReviewer":"user","sandboxPolicy":{"type":"dangerFullAccess"},
        "input":[{"type":"text","text":prompt,"text_elements":[]}]
    })).await;
    if let Some(usage) = client.usage.take() {
        crate::db::conversation_context::usage(&run.data_root, &run.operation_id, usage).await;
    }
    outcome
}

#[cfg(test)]
mod direct_shell_probe {
    use super::*;
    use crate::harnesses::{ProcessTree as Tree, worker_scope_proven_empty};
    use std::{
        os::unix::fs::{DirBuilderExt, PermissionsExt},
        process::Command as StdCommand,
    };
    use tokio::{
        io::{AsyncReadExt, BufReader},
        process::Command,
    };
    use uuid::Uuid;

    struct TempRoot(PathBuf);

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn find_codex() -> PathBuf {
        std::env::var_os("PATH")
            .into_iter()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .map(|dir| dir.join("codex"))
            .find_map(|cand| {
                let path = cand.canonicalize().ok()?;
                let meta = fs::metadata(&path).ok()?;
                (meta.is_file() && meta.permissions().mode() & 0o111 != 0).then_some(path)
            })
            .expect("installed codex on PATH")
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let out = StdCommand::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .expect("utf8")
            .trim()
            .to_owned()
    }

    fn collect_jsonl(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_jsonl(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                out.push(path);
            }
        }
    }

    #[tokio::test]
    #[ignore = "live installed Codex direct shell/PTY probe (requires SAKTI_LIVE_CODEX_DIRECT_SHELL=1)"]
    async fn live_direct_shell_pty_scoped_worker() {
        assert_eq!(
            std::env::var("SAKTI_LIVE_CODEX_DIRECT_SHELL").as_deref(),
            Ok("1"),
            "set SAKTI_LIVE_CODEX_DIRECT_SHELL=1 to run the live direct shell/PTY probe"
        );
        let exe = find_codex();
        let version = String::from_utf8(
            StdCommand::new(&exe)
                .arg("--version")
                .output()
                .expect("codex --version")
                .stdout,
        )
        .expect("utf8")
        .trim()
        .to_owned();
        let login = CodexLogin::configured().expect("configured Codex login");
        let model =
            std::env::var("SAKTI_CODEX_DIRECT_MODEL").unwrap_or_else(|_| "gpt-6-luna".to_owned());
        let effort =
            std::env::var("SAKTI_CODEX_DIRECT_EFFORT").unwrap_or_else(|_| "low".to_owned());

        let raw = std::env::temp_dir().join(format!("sakti-codex-direct-pty-{}", Uuid::new_v4()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&raw)
            .expect("create private temp root");
        let guard = TempRoot(raw.canonicalize().expect("canonical tempdir"));
        let root = guard.0.clone();
        let data_root = root.join("data");
        let home = root.join("home");
        let codex_home = home.join(".codex");
        let repo = root.join("repo");
        for dir in [&data_root, &home, &codex_home, &repo] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(dir)
                .expect("create private dir");
        }
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.name", "Sakti Probe"]);
        git(&repo, &["config", "user.email", "probe@sakti.local"]);
        fs::write(repo.join("README.md"), "seed\n").expect("seed file");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "Initial commit"]);
        let base_oid = git(&repo, &["rev-parse", "HEAD"]);

        login
            .install(&codex_home.join("auth.json"))
            .expect("install access-only auth");
        let op = Uuid::new_v4().to_string();

        let mut cmd = Command::new(&exe);
        cmd.arg("app-server")
            .args([
                "--strict-config",
                "-c",
                "cli_auth_credentials_store=\"file\"",
                "-c",
                "features.goals=false",
                "-c",
                "features.code_mode.direct_only_tool_namespaces=[\"functions\"]",
            ])
            .current_dir(&repo)
            .env("HOME", &home)
            .env("CODEX_HOME", &codex_home)
            .env("NO_COLOR", "1");

        let data_for_spawn = data_root.clone();
        let op_for_spawn = op.clone();
        let mut tree = tokio::task::spawn_blocking(move || {
            Tree::required_worker_scope(cmd, &data_for_spawn, &op_for_spawn)
        })
        .await
        .expect("spawn_blocking join")
        .expect("required_worker_scope launch");

        let stderr_drain = tree.child.stderr.take().map(|mut err| {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                }
            })
        });
        let mut input = tree.child.stdin.take().expect("piped stdin");
        let mut output = BufReader::new(tree.child.stdout.take().expect("piped stdout"));

        let mut client = client::Client::new(login.owner(), false);
        let mut io = client::Wire {
            input: &mut input,
            output: &mut output,
        };
        let init = client
            .initialize(&mut io, &codex_home)
            .await
            .expect("initialize with known-account binding");
        assert!(
            init["userAgent"].as_str().is_some_and(|ua| !ua.is_empty()),
            "missing userAgent"
        );
        let opened = client
            .open(
                &mut io,
                json!({
                    "cwd": repo,
                    "model": model,
                    "modelProvider": "openai",
                    "ephemeral": false,
                    "approvalPolicy": "never",
                    "approvalsReviewer": "user",
                    "sandbox": "danger-full-access",
                    "config": {
                        "mcp_servers": {},
                        "model_reasoning_effort": effort,
                    }
                }),
                false,
                false,
            )
            .await
            .expect("thread/start");
        let tid = opened["thread"]["id"]
            .as_str()
            .expect("thread id")
            .to_owned();
        let selected = opened["model"].as_str().expect("selected model").to_owned();
        let selected_effort = opened["reasoningEffort"]
            .as_str()
            .unwrap_or(&effort)
            .to_owned();

        let verified = tree.verify();
        assert!(
            verified.is_ok(),
            "scope membership verify failed: {verified:?}"
        );

        let mut cancel = None;
        let reply = client
            .turn(
                &mut io,
                json!({
                    "threadId": tid,
                    "cwd": repo,
                    "model": selected,
                    "effort": selected_effort,
                    "approvalPolicy": "never",
                    "approvalsReviewer": "user",
                    "sandboxPolicy": {"type": "dangerFullAccess"},
                    "input": [{
                        "type": "text",
                        "text": "Using exec_command with tty=true, run a single shell command that writes the exact line 'direct-shell-pty-ok' to direct-pty-proof.txt, verifies `test -t 0` or PTY execution, stages direct-pty-proof.txt, and creates a git commit with message 'Direct shell PTY proof'. Then reply DIRECT_PTY_DONE.",
                        "text_elements": []
                    }]
                }),
                &mut cancel,
                None,
                || {},
            )
            .await
            .expect("direct shell/PTY turn");

        drop(input);
        drop(output);
        if let Some(drain) = stderr_drain {
            let _ = drain.await;
        }
        tree.reap().await.expect("reap worker scope");

        let data_for_check = data_root.clone();
        let op_for_check = op.clone();
        let empty = tokio::task::spawn_blocking(move || {
            worker_scope_proven_empty(&data_for_check, &op_for_check)
        })
        .await
        .expect("empty proof join")
        .expect("empty proof");
        assert_eq!(empty, Some(true), "worker scope must be proven empty");

        let receipt: Value = serde_json::from_slice(
            &fs::read(data_root.join(format!("acp-scopes/worker-{op}.json")))
                .expect("scope receipt"),
        )
        .expect("receipt json");
        assert_eq!(receipt["empty"], true);
        assert_eq!(receipt["operation"], op);

        // Verify rollout recorded direct exec_command (shell/PTY) and zero Code Mode exec calls.
        let mut rollouts = Vec::new();
        collect_jsonl(&codex_home.join("sessions"), &mut rollouts);
        assert!(!rollouts.is_empty(), "expected non-ephemeral rollout");
        let mut direct_exec_calls = 0usize;
        let mut tty_true_calls = 0usize;
        let mut code_mode_calls = 0usize;
        let mut exec_exit_zero = 0usize;
        let mut saw_eperm = false;
        for path in &rollouts {
            for line in fs::read_to_string(path).expect("read rollout").lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if v["type"] == "response_item" {
                    let payload = &v["payload"];
                    match payload["type"].as_str() {
                        Some("function_call") => match payload["name"].as_str() {
                            Some("exec_command") => {
                                direct_exec_calls += 1;
                                if payload["arguments"].as_str().is_some_and(|a| {
                                    a.contains("\"tty\":true") || a.contains("\"tty\": true")
                                }) {
                                    tty_true_calls += 1;
                                }
                            }
                            Some("exec") => code_mode_calls += 1,
                            _ => {}
                        },
                        Some("custom_tool_call") if payload["name"] == "exec" => {
                            code_mode_calls += 1;
                        }
                        Some("function_call_output") => {
                            let out = payload["output"].as_str().unwrap_or("");
                            if out.contains("Process exited with code 0") {
                                exec_exit_zero += 1;
                            }
                            if out.contains("Operation not permitted") || out.contains("EPERM") {
                                saw_eperm = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        assert!(
            direct_exec_calls >= 1,
            "expected direct exec_command call in rollout; direct={direct_exec_calls}, code_mode={code_mode_calls}"
        );
        assert_eq!(
            code_mode_calls, 0,
            "direct shell/PTY probe must not fall back to Code Mode exec"
        );
        assert!(
            exec_exit_zero >= 1 && !saw_eperm,
            "expected clean exit code 0 without EPERM; exit_zero={exec_exit_zero}, eperm={saw_eperm}"
        );

        // Git commit and clean tree proof.
        let head_oid = git(&repo, &["rev-parse", "HEAD"]);
        assert_ne!(head_oid, base_oid, "expected new worker commit");
        assert_eq!(git(&repo, &["rev-parse", "HEAD^"]), base_oid);
        assert_eq!(
            fs::read_to_string(repo.join("direct-pty-proof.txt")).expect("proof file"),
            "direct-shell-pty-ok\n"
        );
        assert_eq!(
            git(&repo, &["--no-optional-locks", "status", "--porcelain"]),
            ""
        );

        println!(
            "direct_shell_pty_verified: version={version} model={selected} effort={selected_effort} direct_exec_calls={direct_exec_calls} tty_true_calls={tty_true_calls} code_mode_calls={code_mode_calls} exec_exit_zero={exec_exit_zero} head_oid={head_oid} scope_empty=true reply_bytes={}",
            reply.len()
        );
    }
}
