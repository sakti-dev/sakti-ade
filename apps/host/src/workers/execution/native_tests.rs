//! Complement worker_native_resume's Host/SQLite crash matrix by driving
//! the actual private candidate functions. These tests are NOT enrollment.
#[path = "../../harnesses/providers/vibe/tests/codedb.rs"]
mod codedb_vibe;

use super::{PermissionMode, Registration, candidates, native_registrations, pi};
use crate::{
    harnesses::{
        self,
        process::scopes::{self, Live, Manager, Receipt},
        worker_rpc::fixture,
    },
    lifecycle_contract::{AttemptKey, BuildKey, SliceDeclaration},
    work_slices::trees,
    worker_execution::{
        CompletedChatTurn, FollowUp, WorkerEvent, WorkerRun,
        native_resume::{Request, Response, evidence},
    },
};
use sakti_runtime_contract::DispatchState;
use serde_json::{Value, json};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
};
use tokio::{
    process::Command,
    sync::{mpsc, watch},
};

fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Default)]
struct Scope(Mutex<Option<(u32, Live)>>);

impl Manager for Scope {
    fn available(&self) -> bool {
        true
    }

    fn start(&self, r: &Receipt, pid: u32) -> io::Result<()> {
        let live = Live {
            invocation: uuid::Uuid::new_v4().simple().to_string(),
            group: format!("/user.slice/{}/{}", r.slice(), r.unit),
            populated: true,
        };
        *self.0.lock().unwrap() = Some((pid, live));
        Ok(())
    }

    fn inspect(&self, _: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>> {
        Ok(self.0.lock().unwrap().as_ref().map(|(owner, live)| {
            assert!(pid.is_none_or(|p| p == *owner));
            live.clone()
        }))
    }

    fn kill(&self, _: &Receipt) -> io::Result<()> {
        self.0.lock().unwrap().take();
        Ok(())
    }
}

struct Case {
    run: WorkerRun,
    dir: PathBuf,
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.run.data_root);
    }
}

fn mkdir(dir: &Path) {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .unwrap();
}

fn case(agent: &str) -> Case {
    let root = std::env::temp_dir().canonicalize().unwrap().join(id());
    let mission = id();
    let build = id();
    let attempt = id();
    let project = id();
    let dir = root.join("worker-native").join(&attempt);
    let cwd = trees::path(&root, &mission, &attempt);
    mkdir(&cwd);
    mkdir(&dir);
    let (model, key) = match agent {
        "codex" => ("selected", "reasoning_effort"),
        "pi" => ("openai/selected", "thought_level"),
        "mistral-vibe" => ("selected", "thinking"),
        _ => ("selected", "thought_level"),
    };
    let run = WorkerRun {
        native_epoch: None,
        build: BuildKey {
            mission_id: mission.clone(),
            build_id: build.clone(),
            spec_revision: 1,
        },
        attempt: AttemptKey {
            build_id: build,
            project_id: project.clone(),
            slice_id: "api".into(),
            attempt_id: attempt,
        },
        cwd,
        data_root: root,
        operation_id: id(),
        selection: serde_json::from_value(json!({"profile_id":null,"configuration":{
            "agent_id":agent,"model":model,"options":{(key):"high"}
        }}))
        .unwrap(),
        permission_mode: PermissionMode::FullAccess,
        slice: SliceDeclaration {
            worker: None,
            id: "api".into(),
            project_id: project,
            title: "Fixture".into(),
            objective: "No tools".into(),
            depends_on: vec![],
        },
        required_skills: String::new(),
        specification: serde_json::from_value(json!({"mission_id":mission,"revision":1,
            "origin":"user","source_turn_id":null,"content":{"markdown":"test","projects":[]}}))
        .unwrap(),
        checkpoint: None,
        answer: None,
        follow_up: None,
    };
    Case { run, dir }
}

async fn exchange(
    c: &Case,
    entry: Registration,
    scenario: &str,
    old: Option<&str>,
) -> Option<String> {
    let mut run = c.run.clone();
    let root = &c.run.data_root;
    let h = harnesses::open(root).unwrap();
    let operation = id();
    run.operation_id.clone_from(&operation);
    if let Some(prior) = old {
        run.follow_up = Some(FollowUp {
            message_sequence: 2,
            text: "CURRENT_ONLY".into(),
            prior: vec![],
        });
        fs::write(root.join("prior"), prior).unwrap();
    }
    for name in ["create", "dispatch", "trace"] {
        let _ = fs::remove_file(root.join(name));
    }
    fs::write(root.join("case"), scenario).unwrap();
    let verified = (entry.verified)(&h, &run).unwrap();
    let port = (entry.port)(h, c.dir.clone());
    let (events, mut rx) = mpsc::channel(8);
    let (_stop, signal) = watch::channel(false);
    let task = tokio::spawn(port(run.clone(), events, signal));
    let mut ready = None;
    let mut launched = false;
    let mut opened = false;
    let mut replacing = false;
    let mut sent = false;
    while let Some(event) = rx.recv().await {
        match event {
            WorkerEvent::Launched(_, ack) => {
                assert!(!launched);
                assert_eq!(
                    scopes::worker_scope_proven_empty(root, &operation).unwrap(),
                    Some(false)
                );
                launched = true;
                ack.send(()).unwrap();
            }
            WorkerEvent::Native(event) => {
                assert!(launched && !sent && event.operation == operation);
                let response = match event.request {
                    Request::Principal(_) => panic!("managed fixture has no keyring principal"),
                    Request::Open => {
                        assert!(!opened);
                        opened = true;
                        if old.is_none() {
                            fs::write(root.join("create"), "").unwrap();
                        }
                        Response::Open {
                            store: c.dir.clone(),
                            restore: old.map(str::to_owned),
                        }
                    }
                    Request::Missing { id } => {
                        assert!(opened && !replacing && scenario == "missing");
                        assert!(old == Some(id.as_str()));
                        assert!((verified.missing)(&run, &c.dir, &id));
                        replacing = true;
                        fs::write(root.join("create"), "").unwrap();
                        Response::Replacement
                    }
                    Request::Ready {
                        id,
                        policy,
                        bridge_context,
                    } => {
                        assert!(opened && ready.is_none() && bridge_context.is_none());
                        assert_eq!(verified.policy, policy);
                        assert!((verified.session)(&run, &c.dir, &id));
                        if let Some(previous) = old {
                            assert_eq!(previous == id, !replacing);
                        }
                        ready = Some(id);
                        Response::Prompt {
                            history: replacing.then(|| {
                                vec![CompletedChatTurn {
                                    user: None,
                                    assistant: "PRIOR_ONLY".into(),
                                }]
                            }),
                        }
                    }
                };
                assert!(event.ack.send(response).is_ok());
            }
            WorkerEvent::Dispatch(ack) => {
                assert!(ready.is_some() && !sent);
                sent = true;
                fs::write(root.join("dispatch"), "").unwrap();
                ack.send(()).unwrap();
            }
            _ => panic!("unexpected output or action from controlled peer"),
        }
    }
    let result = task.await.unwrap();
    let trace = fs::read_to_string(root.join("trace")).unwrap_or_default();
    let prompt_count = trace
        .lines()
        .filter(|s| matches!(*s, "session/prompt" | "turn/start"))
        .count();
    assert_eq!(prompt_count, usize::from(sent));
    assert_eq!(replacing, scenario == "missing");
    assert_eq!(
        scopes::worker_scope_proven_empty(root, &operation).unwrap(),
        Some(true)
    );
    match scenario {
        "first" | "restore" | "missing" => {
            assert!(sent && result.is_ok());
        }
        "uncertain" => {
            assert!(sent && result.unwrap_err().dispatch == DispatchState::Dispatched);
        }
        _ => {
            assert!(!sent && result.is_err());
        }
    }
    ready
}

#[tokio::test]
async fn managed_candidates_do_not_enroll_or_replay() {
    let enrolled = native_registrations();
    assert_eq!(enrolled.len(), 3);
    assert_eq!(
        enrolled
            .iter()
            .map(|row| (row.agent, row.mode))
            .collect::<Vec<_>>(),
        [
            ("codex", PermissionMode::FullAccess),
            ("mistral-vibe", PermissionMode::FullAccess),
            ("pi", PermissionMode::FullAccess)
        ]
    );
    for entry in candidates().into_iter().filter(|r| r.agent != "pi") {
        let c = case(entry.agent);
        let root = &c.run.data_root;
        scopes::recover(root, Arc::new(Scope::default())).unwrap();
        fixture::install(root, entry.agent);
        let sid = exchange(&c, entry, "first", None).await.unwrap();
        for scenario in ["restore", "busy", "foreign", "ambiguous", "uncertain"] {
            exchange(&c, entry, scenario, Some(&sid)).await;
        }
        // The Host crash matrix, not this isolated transport harness, owns
        // replay authority. Exercise absence on a separate, clean attempt.
        let clean = case(entry.agent);
        let root = &clean.run.data_root;
        scopes::recover(root, Arc::new(Scope::default())).unwrap();
        fixture::install(root, entry.agent);
        let prior = exchange(&clean, entry, "first", None).await.unwrap();
        for file in fs::read_dir(&clean.dir).unwrap() {
            let path = file.unwrap().path();
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        assert!(
            exchange(&clean, entry, "missing", Some(&prior))
                .await
                .is_some()
        );
    }
}

#[tokio::test]
async fn pi_switch_verifies_the_owned_file_and_each_mode_separately() {
    let mut c = case("pi");
    let mut policies = std::collections::BTreeSet::new();
    for entry in candidates().into_iter().filter(|r| r.agent == "pi") {
        c.run.permission_mode = entry.mode;
        c.run.operation_id = id();
        let mut restore = None;
        for scenario in ["first", "restore", "busy", "foreign", "cancelled"] {
            fs::write(c.run.data_root.join("case"), scenario).unwrap();
            let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
                .map(|path| path.join("python3"))
                .find(|path| path.is_absolute() && path.is_file())
                .unwrap();
            let mut child = Command::new(python)
                .args(["-c", include_str!("native_peer.py"), "pi"])
                .current_dir(&c.run.cwd)
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let result =
                pi::controlled_switch(&c.run, &c.dir, restore.as_deref(), &mut child).await;
            assert!(child.wait().await.unwrap().success());
            let path = c.dir.join("session");
            if scenario == "first" {
                assert!(policies.insert(result.unwrap()));
                let mut bytes = fs::read_to_string(&path).unwrap();
                let header: Value = serde_json::from_str(&bytes).unwrap();
                restore = Some(header["id"].as_str().unwrap().to_owned());
                let message = json!({"type":"message","id":"a","parentId":null,
                    "message":{"role":"user"}});
                bytes.push_str(&format!("{message}\n"));
                fs::write(path, bytes).unwrap();
            } else {
                assert_eq!(result.is_ok(), scenario == "restore");
            }
        }
        fs::remove_file(c.dir.join("session")).unwrap();
    }
    assert_eq!(policies.len(), 3);
}

#[test]
fn foreign_or_ambiguous_store_never_means_missing() {
    for entry in candidates() {
        let c = case(entry.agent);
        let sid = id();
        let path = c.dir.join("session");
        assert!(evidence::missing(&c.run, &c.dir, &sid));
        symlink(&c.run.cwd, &path).unwrap();
        assert!(!evidence::missing(&c.run, &c.dir, &sid));
        assert!(!evidence::session(&c.run, &c.dir, &sid));
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"{\"id\":0,\"id\":1}\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!evidence::missing(&c.run, &c.dir, &sid));
        assert!(!evidence::session(&c.run, &c.dir, &sid));
    }
}

#[tokio::test]
async fn restricted_switch_requires_a_new_operation_and_exact_session_witness() {
    let mut c = case("pi");
    for mode in [PermissionMode::AskForApproval, PermissionMode::AcceptEdits] {
        c.run.operation_id = id();
        c.run.permission_mode = mode;
        let dir = c.run.data_root.join("rp").join(&c.run.operation_id);
        mkdir(&dir);
        let sid = id();
        let context = evidence::bridge_context(&c.run).unwrap();
        fs::write(dir.join("context"), context).unwrap();
        fs::write(dir.join("hook.mjs"), crate::worker_pi_extension()).unwrap();
        let script = r#"
            import { pathToFileURL } from 'node:url';
            const [hook, id, file] = process.argv.slice(1);
            const {default: install} = await import(pathToFileURL(hook));
            const handlers = {};
            install({on: (name, f) => {handlers[name] = f;}});
            const ctx = {cwd:process.cwd(), sessionManager:{
                getSessionId: () => id, getSessionFile: () => file
            }};
            handlers.session_start({reason:"startup"}, ctx);
            const result = await handlers.tool_call({toolCallId:"before"}, ctx);
            if (!result?.block) process.exit(2);
            handlers.session_start({reason:"resume"}, ctx);
        "#;
        let node = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|path| path.join("node"))
            .find(|path| path.is_absolute() && path.is_file())
            .unwrap();
        assert!(!pi::controlled_proof(&c.run, &c.dir, &sid));
        let result = Command::new(node)
            .args(["--input-type=module", "-e", script])
            .arg(dir.join("hook.mjs"))
            .arg(&sid)
            .arg(c.dir.join("session"))
            .current_dir(&c.run.cwd)
            .env_clear()
            .env("SAKTI_PI_NATIVE", "1")
            .env("SAKTI_PI_SOCKET", dir.join("s"))
            .env("SAKTI_PI_SECRET", "a".repeat(64))
            .status()
            .await
            .unwrap();
        assert!(result.success());
        assert!(pi::controlled_proof(&c.run, &c.dir, &sid));
        assert!(!pi::controlled_proof(&c.run, &c.dir, &id()));
        c.run.operation_id = id();
        assert!(!pi::controlled_proof(&c.run, &c.dir, &sid));
    }
}
