//! Simulated native protocols. Never enrolled by production or fed an account.
//! Only the adapter and scope receipt lookup are substituted; the Worker
//! event barriers, SQLite writer, Git checks and recovery pump are real.
mod rpc;
use super::*;
use harnesses::Harnesses;
use lifecycle_contract::PermissionMode;
use std::{
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{ChildStdin, ChildStdout},
    sync::{mpsc, oneshot},
};
use worker_execution::native_resume::{
    self, Negotiation, Registration, Request, Response, Verified,
};
use worker_runtime_contract::{PermissionProof, PiRestriction};

fn worker_scope_proven_empty(root: &Path, operation: &str) -> io::Result<Option<bool>> {
    match fs::read(root.join(operation)) {
        Ok(bytes) if bytes == b"gone" => Ok(Some(true)),
        Ok(bytes) if bytes == b"live" => Ok(Some(false)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        _ => Err(io::Error::other("ambiguous")),
    }
}

fn owned(run: &WorkerRun, dir: &Path, expected: &str) -> bool {
    let path = dir.join("session");
    path.symlink_metadata().is_ok_and(|m| {
        m.is_file()
            && m.mode() & 0o777 == 0o600
            && m.nlink() == 1
            && m.len() <= 8192
            && m.uid() == unsafe { libc::geteuid() }
    }) && fs::read_dir(dir).is_ok_and(|entries| entries.count() == 1)
        && fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            == Some(json!({"id":expected, "cwd":run.cwd,
                           "adapter":run.selection.configuration.agent_id}))
}

// Keep the production inventory checks in this harness, including Vibe's
// separate active manifest and installation ledger. No provider is invoked.
pub fn provision_vibe(f: &Case) {
    f.peer("ok");
    let base = f.data.join("harnesses");
    let active: Value =
        serde_json::from_slice(&fs::read(base.join("mistral-vibe/active.json")).unwrap()).unwrap();
    let op = active["op"].as_str().unwrap();
    let ledger = json!({
        "latest": {"mistral-vibe": op},
        "by_id": {(op): {
            "agent_id": "mistral-vibe", "requested_version": "3.2.1", "request_id": op,
            "active_version": "3.2.1", "state": "installed", "error_code": null
        }}
    });
    fs::write(base.join("operations.json"), ledger.to_string()).unwrap();
}

fn scenario(root: &Path) -> String {
    fs::read_to_string(root.join("scenario")).unwrap()
}

fn verified(_: &Harnesses, run: &WorkerRun) -> Option<Verified> {
    assert!(
        run.follow_up
            .as_ref()
            .is_none_or(|turn| turn.prior.is_empty())
    );
    let case = scenario(&run.data_root);
    (case != "no verifier").then_some(Verified {
        requires_principal: false,
        first_session_pending: false,
        install: if run.data_root.join("changed").exists() {
            [3; 32]
        } else {
            [1; 32]
        },
        policy: if case == "changed policy" {
            [4; 32]
        } else {
            [2; 32]
        },
        session: owned,
        missing: |run, dir, _| {
            scenario(&run.data_root) == "ambiguous store"
                || fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
        },
    })
}

pub fn full(agent: &'static str) -> Registration {
    Registration {
        agent,
        mode: PermissionMode::FullAccess,
        verified,
        port: |_, store| {
            assert!(store.is_absolute() && store.canonicalize().unwrap() == store);
            assert_eq!(store.metadata().unwrap().mode() & 0o777, 0o700);
            let case = scenario(store.parent().unwrap().parent().unwrap());
            port(&case, Some(store))
        },
    }
}

pub fn open(root: PathBuf, case: &str, native: bool) -> Service {
    fs::write(root.join("scenario"), case).unwrap();
    let h = harnesses::open(&root).unwrap();
    let mut entries = vec![
        full("codex"),
        full("antigravity"),
        full("mistral-vibe"),
        full("pi"),
        Registration {
            mode: PermissionMode::AskForApproval,
            ..full("pi")
        },
        Registration {
            mode: PermissionMode::AcceptEdits,
            ..full("pi")
        },
    ];
    if (!native && case == "initial") || case == "missing registration" {
        entries.clear();
    } else if case == "wrong mode" {
        entries.retain(|e| e.mode != PermissionMode::FullAccess);
    }
    let ready = case != "provider unready";
    let backends = ["pi", "codex", "antigravity"]
        .into_iter()
        .map(|agent| {
            use worker_runtime_contract::{
                Enforcement, Mode, ModeCapability, ProviderCapability, Resume,
            };
            dispatch::Backend {
                capability: Arc::new(move |_| {
                    restricted::capabilities(ProviderCapability {
                        agent_id: agent.into(),
                        ready,
                        blocker: (!ready).then(|| "runtime_unavailable".into()),
                        modes: vec![ModeCapability {
                            mode: Mode::FullAccess,
                            enforcement: Enforcement::Native,
                            restart_on_change: true,
                            pending_action_resume: Resume::NoPendingAction,
                        }],
                    })
                }),
                port: port(
                    if case == "legacy" {
                        "legacy"
                    } else {
                        "initial"
                    },
                    None,
                ),
            }
        })
        .collect();
    let (managed, mut gate) = dispatch::ports(h, backends, entries).unwrap();
    gate.scope = worker_scope_proven_empty;
    // Vibe's legacy port normally launches the real managed adapter. Replace
    // only that route in the v14 fixture, never a bound failure.
    let legacy: WorkerPort = Arc::new(move |run, events, stop| {
        if run.selection.configuration.agent_id == "mistral-vibe" {
            let case = if run.follow_up.is_some() {
                "legacy"
            } else {
                "initial"
            };
            port(case, None)(run, events, stop)
        } else {
            managed(run, events, stop)
        }
    });
    worker_execution::open(root, legacy)
        .unwrap()
        .with_native_gate(gate)
}

fn methods(adapter: &str) -> [&'static str; 3] {
    match adapter {
        "codex" => ["thread/resume", "thread/start", "turn/start"],
        "mistral-vibe" => ["session/load", "session/new", "session/prompt"],
        "antigravity" => ["session/resume", "session/new", "session/prompt"],
        "pi" => ["switch_session", "new_session", "prompt"],
        _ => unreachable!(),
    }
}

type Tx = mpsc::Sender<WorkerEvent>;
async fn barrier(tx: &Tx, launch: Option<u32>) -> Result<(), Code> {
    let (mark, ack) = oneshot::channel();
    tx.send(match launch {
        Some(pid) => WorkerEvent::Launched(pid, mark),
        None => WorkerEvent::Dispatch(mark),
    })
    .await
    .map_err(|_| Code::Cancelled)?;
    ack.await.map_err(|_| Code::Cancelled)
}

async fn ask(tx: &Tx, run: &WorkerRun, request: Request) -> Result<Response, Code> {
    let (ack, result) = oneshot::channel();
    tx.send(WorkerEvent::Native(Negotiation {
        operation: if scenario(&run.data_root) == "foreign operation" {
            id()
        } else {
            run.operation_id.clone()
        },
        request,
        ack,
    }))
    .await
    .map_err(|_| Code::Cancelled)?;
    result.await.map_err(|_| Code::Cancelled)
}

struct Peer {
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    dispatched: bool,
}

impl Peer {
    async fn send(&mut self, body: Value) -> Result<(), Code> {
        self.input
            .write_all(format!("{body}\n").as_bytes())
            .await
            .map_err(|_| Code::Protocol)
    }

    async fn read(&mut self) -> Result<Value, Code> {
        let line = tokio::time::timeout(Duration::from_secs(2), self.output.next_line())
            .await
            .map_err(|_| Code::Timeout)?
            .map_err(|_| Code::Protocol)?
            .filter(|v| v.len() <= 8192)
            .ok_or(Code::Protocol)?;
        serde_json::from_str(&line).map_err(|_| Code::Protocol)
    }

    async fn exchange(
        &mut self,
        tx: &Tx,
        run: WorkerRun,
        capture: Option<&Path>,
        bridge: Option<PiRestriction>,
    ) -> Result<(), Code> {
        let [restore, create, prompt] = methods(&run.selection.configuration.agent_id);
        let (store, old) = if let Some(expected) = capture {
            if let Some(turn) = &run.follow_up {
                assert!(turn.prior.is_empty());
            }
            let Response::Open { store, restore } = ask(tx, &run, Request::Open).await? else {
                return Err(Code::Protocol);
            };
            assert!(store == expected);
            let attempt = &run.attempt.attempt_id;
            let name = run
                .native_epoch
                .as_ref()
                .map_or_else(|| attempt.clone(), |epoch| format!("{attempt}-{epoch}"));
            assert_eq!(store, run.data_root.join("worker-native").join(name));
            (Some(store), restore)
        } else {
            (None, None)
        };
        let new = json!({"method":create,"directory":store,"cwd":run.cwd});
        let agent = run.selection.configuration.agent_id.as_str();
        let frame = if let Some(id) = &old {
            let init = self.read().await?;
            let body = match agent {
                "codex" => native_resume::codex::restore(&run, id),
                "pi" => native_resume::pi::restore(&run, store.as_deref().unwrap()),
                "mistral-vibe" => harnesses::worker_load(&init, &run.cwd, id),
                "antigravity" => native_resume::antigravity::restore(&run, &init, id),
                _ => None,
            }
            .ok_or(Code::PolicyUnsupported)?;
            assert!(body["method"] == restore || body["type"] == restore);
            json!({"method":restore,"directory":store,"cwd":run.cwd,"id":id,"body":body})
        } else {
            new.clone()
        };
        self.send(frame).await?;
        let mut response = self.read().await?;
        // Exactly one bounded, same-thread historic message is allowed here.
        // It is not sent through WorkerEvent::Text or an approval handler.
        if response["state"] == "history" {
            if response["id"].as_str() != old.as_deref() || old.is_none() {
                return Err(Code::Protocol);
            }
            response = self.read().await?;
        } else if response["state"] == "missing" {
            let id = old.as_deref().ok_or(Code::Protocol)?;
            if response != json!({"state":"missing","id":id})
                || !matches!(
                    ask(tx, &run, Request::Missing { id: id.to_owned() }).await?,
                    Response::Replacement
                )
            {
                return Err(Code::Protocol);
            }
            if scenario(&run.data_root) == "duplicate missing" {
                assert!(
                    ask(tx, &run, Request::Missing { id: id.to_owned() })
                        .await
                        .is_err()
                );
                return Err(Code::Protocol);
            }
            self.send(new).await?;
            response = self.read().await?;
        }
        if response["state"] != "idle" {
            return Err(Code::Protocol);
        }
        let session = response["id"].as_str().ok_or(Code::Protocol)?;
        let base = r#"{"slice":"api"}"#.to_owned();
        let body = if capture.is_some() {
            let state = &response["native"];
            let idle = match agent {
                "codex" => native_resume::codex::idle(state, &run, session),
                "pi" => native_resume::pi::idle(state, store.as_deref().unwrap(), session),
                _ => state["sessionId"] == session && state["busy"] == false,
            };
            if !idle {
                return Err(Code::PolicyUnsupported);
            }
            let policy = if response["policy"] == "verified" {
                [2; 32]
            } else {
                [0; 32]
            };
            let ready = Request::Ready {
                id: session.to_owned(),
                policy,
                bridge_context: bridge.as_ref().map(|pi| {
                    let base = run.data_root.join("rp").join(&run.operation_id);
                    assert_eq!(pi.socket_path, base.join("s"));
                    assert_eq!(pi.extension_path, base.join("hook.mjs"));
                    assert!(pi.socket_path.exists() && !pi.secret.is_empty());
                    fs::read_to_string(base.join("context")).unwrap()
                }),
            };
            match ask(tx, &run, ready).await? {
                Response::Prompt { history } => run.prompt_with_native(base, history)?,
                Response::Recover { commit } => {
                    assert_eq!(scenario(&run.data_root), "recover timeout");
                    assert_eq!(
                        commit,
                        crate::mission_diff_fixtures::git(&run.cwd, &["rev-parse", "HEAD"])
                    );
                    run.recovery_prompt(base, &commit)?
                }
                _ => return Err(Code::Protocol),
            }
        } else {
            run.prompt_with_chat(base)?
        };
        let input: Value = serde_json::from_str(&body[body.find('{').unwrap()..]).unwrap();
        if scenario(&run.data_root) == "drift after ready" {
            fs::write(run.data_root.join("changed"), "").unwrap();
        }
        barrier(tx, None).await?;
        self.dispatched = true;
        self.send(json!({"method":prompt,"id":session,"chat":input["worker_chat"]}))
            .await?;
        if bridge.is_some() {
            // The approval is for a simulated action, never an actual tool.
            // Its proof is generated anew, even for the same action digest.
            let proof = PermissionProof {
                attempt_id: run.attempt.attempt_id.clone(),
                permission_id: id(),
                action_sha256: "a".repeat(64),
                context_sha256: fs::read_to_string(
                    run.data_root
                        .join("rp")
                        .join(&run.operation_id)
                        .join("context"),
                )
                .unwrap(),
            };
            let (ack, committed) = oneshot::channel();
            tx.send(WorkerEvent::RequestAction {
                proof: proof.clone(),
                summary: "Synthetic operation".into(),
                ack,
            })
            .await
            .unwrap();
            assert!(committed.await.unwrap());
            let (ack, granted) = oneshot::channel();
            tx.send(WorkerEvent::AuthorizeAction { proof, ack })
                .await
                .unwrap();
            if granted.await.unwrap() {
                let mut f = fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(run.data_root.join("allowed"))
                    .unwrap();
                writeln!(f, "{}", run.operation_id).unwrap();
            }
        }
        let reply = self.read().await?;
        assert_eq!(reply["state"], "reply");
        match scenario(&run.data_root).as_str() {
            "committed timeout" => {
                fs::write(run.cwd.join("recovered.txt"), "already committed\n").unwrap();
                crate::mission_diff_fixtures::git(&run.cwd, &["add", "recovered.txt"]);
                crate::mission_diff_fixtures::git(
                    &run.cwd,
                    &["commit", "-qm", "Committed before timeout"],
                );
                return Err(Code::Timeout);
            }
            "dirty worktree" => fs::write(run.cwd.join("untracked"), "not clean").unwrap(),
            "session changed" => fs::remove_file(store.unwrap().join("session")).unwrap(),
            "uncertain send" => return Err(Code::Timeout),
            _ => {}
        }
        tx.send(WorkerEvent::Text(
            reply["text"].as_str().unwrap().to_owned(),
        ))
        .await
        .map_err(|_| Code::Cancelled)
    }
}

async fn run_peer(
    run: WorkerRun,
    tx: Tx,
    scenario: String,
    capture: Option<PathBuf>,
    bridge: Option<PiRestriction>,
) -> Result<(), RunFailure> {
    let receipt = run.data_root.join(&run.operation_id);
    let mut routes = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(run.data_root.join("routes"))
        .unwrap();
    writeln!(
        routes,
        "{}",
        if capture.is_some() {
            "native"
        } else {
            "legacy"
        }
    )
    .unwrap();
    let mut child = tokio::process::Command::new("python3")
        .arg("-I")
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/worker_native_resume_fixtures/peer.py"),
        )
        .arg(&run.selection.configuration.agent_id)
        .arg(&scenario)
        .arg(run.data_root.join("trace"))
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .current_dir(&run.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    if capture.is_some() && scenario != "group fallback" {
        fs::write(&receipt, b"live").unwrap();
    }
    let mut peer = Peer {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()).lines(),
        dispatched: false,
    };
    let outcome = match barrier(&tx, child.id()).await {
        Ok(()) => peer.exchange(&tx, run, capture.as_deref(), bridge).await,
        Err(code) => Err(code),
    };
    drop(peer.input);
    if outcome.is_err() {
        let _ = child.start_kill();
    }
    let status = child.wait().await.unwrap();
    if capture.is_some() && !matches!(scenario.as_str(), "no cleanup" | "group fallback") {
        fs::write(receipt, b"gone").unwrap();
    }
    if outcome.is_ok() {
        assert!(status.success());
    }
    outcome.map_err(|code| RunFailure {
        code,
        dispatch: if peer.dispatched {
            DispatchState::Dispatched
        } else {
            DispatchState::NotDispatched
        },
    })
}

fn port(scenario: &str, store: Option<PathBuf>) -> WorkerPort {
    let restricted_store = store.clone();
    let case = scenario.to_owned();
    let mode = case.clone();
    restricted::wrap(
        Arc::new(move |run, tx, mut stop| {
            let stopping = case == "manual stop";
            let scenario = if stopping {
                "initial".into()
            } else {
                case.clone()
            };
            let store = store.clone();
            Box::pin(async move {
                run_peer(run, tx, scenario, store, None).await?;
                if stopping {
                    stop.wait_for(|requested| *requested).await.unwrap();
                    return Err(RunFailure {
                        code: Code::Cancelled,
                        dispatch: DispatchState::Dispatched,
                    });
                }
                Ok(())
            })
        }),
        Arc::new(move |run, tx, _, pi| {
            Box::pin(run_peer(
                run,
                tx,
                mode.clone(),
                restricted_store.clone(),
                Some(pi),
            ))
        }),
    )
}
