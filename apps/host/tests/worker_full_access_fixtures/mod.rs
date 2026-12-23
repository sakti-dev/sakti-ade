//! Test parent only. Exercise the actual registry, Active verifier, confinement,
//! port and Worker types without the service wiring or any live account.
#[path = "../../src/harnesses/acp/mod.rs"]
mod acp;
use installation::archive;
#[path = "../../src/harnesses/catalog.rs"]
pub(crate) mod catalog;
#[path = "../../src/toolkits/codedb/mod.rs"]
pub(crate) mod codedb;
#[path = "../../src/harnesses/disk.rs"]
mod disk;
#[path = "../../src/harnesses/installation/mod.rs"]
mod installation;
#[path = "../../src/harnesses/launch.rs"]
mod launch;
use providers::pi::config as pi_configured;
#[path = "../../src/harnesses/process/mod.rs"]
mod process;
pub(crate) use process::{Tree as ProcessTree, recover_owned_scopes, worker_scope_proven_empty};
#[path = "../../src/harnesses/providers/mod.rs"]
mod providers;
#[path = "../../src/harnesses/registry.rs"]
mod registry;
#[path = "../../src/harnesses/roles.rs"]
mod roles;
#[path = "../../src/harnesses/turn.rs"]
mod turn;
use acp::session;
pub(crate) use providers::vibe::worker_session::results as vibe_worker_results;
#[path = "../../src/harnesses/providers/vibe/worker/codedb.rs"]
pub(crate) mod codedb_vibe;
#[path = "../../src/toolkits/mod.rs"]
pub(crate) mod toolkits;
#[path = "../../src/harnesses/providers/vibe/worker/command.rs"]
pub(crate) mod vibe_codedb_command;
#[path = "../../src/harnesses/worker_rpc.rs"]
pub(crate) mod worker_rpc;
pub(crate) use session::WorkerSignal;

use crate::{
    AGENT, adapter,
    lifecycle_contract::{AttemptKey, BuildKey, PermissionMode, SliceDeclaration},
    mission_diff_fixtures::{BUILD, MISSION, PROJECT, git},
    worker_execution::{WorkerEvent, WorkerRun},
    worker_execution_fixtures::{Case, id},
    worker_runtime_contract::{Enforcement, Mode, Resume},
};
use sakti_runtime_contract::{DispatchState as D, RunErrorCode as E, RunFailure};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{Mutex, mpsc, watch},
    time::{sleep, timeout},
};

#[derive(Clone)]
pub(crate) struct Harnesses(Arc<Inner>);
struct Inner {
    root: PathBuf,
    mutation: Mutex<()>,
    stop: watch::Sender<bool>,
    assessment_owners: OnceLock<toolkits::codemode::assessment::Owners>,
}
pub(crate) fn open(root: &Path) -> Result<Harnesses, String> {
    Ok(Harnesses(Arc::new(Inner {
        root: root.to_path_buf(),
        mutation: Mutex::new(()),
        stop: watch::channel(false).0,
        assessment_owners: OnceLock::new(),
    })))
}
impl Harnesses {
    pub(crate) fn root(&self) -> PathBuf {
        self.0.root.clone()
    }

    pub(crate) fn ws_publish(
        &self,
        _: sakti_protocol::ConversationScope,
        _: &str,
        _: &str,
        _: sakti_protocol::CodemodeWsEvent,
    ) {
    }

    pub(crate) fn run_port(&self) -> sakti_runtime_contract::RunPort {
        panic!("no read-only runtime in a Worker adapter test")
    }
    fn scoped_port(&self, _: Option<Arc<toolkits::Grant>>) -> sakti_runtime_contract::RunPort {
        panic!("no scoped read-only runtime in a Worker adapter test")
    }
    pub(crate) async fn preflight_default(&self) -> Result<(), String> {
        panic!("no preflight")
    }
    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        self.0.stop.send_replace(true);
        Ok(())
    }
    fn lease(&self) -> Result<Arc<Inner>, E> {
        if *self.0.stop.borrow() {
            return Err(E::Cancelled);
        }
        Ok(self.0.clone())
    }
    fn workspace(&self) -> Result<PathBuf, String> {
        panic!("no install or probe")
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn worker_turn(
        &self,
        _: &Path,
        _: &Path,
        _: &sakti_protocol::AgentConfiguration,
        _: String,
        _: mpsc::Sender<WorkerSignal>,
        _: watch::Receiver<bool>,
        _: &str,
    ) -> Result<(), RunFailure> {
        panic!("must not substitute Vibe")
    }
}

pub struct Peer {
    case: Case,
    pub h: Harnesses,
    pub run: WorkerRun,
    dir: PathBuf,
    exe: PathBuf,
}
pub struct Outcome {
    pub result: Result<(), RunFailure>,
    pub(super) text: String,
    pub(super) dispatches: usize,
    group: Option<u32>,
}

fn script(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let peer = include_str!("peer.py").replace(
        "    assert payload[\"attempt\"]",
        r#"    if case == "chat":
        assert payload["worker_chat"]["current"] == {"text": "🦊 unique", "sequence": 7}
        assert payload["worker_chat"]["prior"] == [{"user": None, "assistant": "first"}]
    assert payload["attempt"]"#,
    );
    fs::write(path, peer).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}
impl Peer {
    pub async fn new(scenario: &str) -> Self {
        let case = Case::new(&["api"]).await;
        let aid = case.reserve("api").await;
        let cwd = case.path(&aid);
        let h = open(&case.data).unwrap();
        let dir = case
            .data
            .join("harnesses")
            .join(AGENT)
            .join("versions")
            .join(id());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("case"), scenario).unwrap();
        let (exe, option) = if AGENT == "codex" {
            process::scopes::recover(&case.data, Arc::new(Scope::default())).unwrap();
            let cli = dir.join("runtime/bin/codex");
            script(&cli);
            installation::codex_release::fixture(&dir);
            (cli, "reasoning_effort")
        } else {
            let exe = dir.join("antigravity");
            script(&exe);
            (exe, "thought_level")
        };
        let run = WorkerRun {
            native_epoch: None,
            required_skills: String::new(),
            build: BuildKey {
                mission_id: MISSION.into(),
                build_id: BUILD.into(),
                spec_revision: 1,
            },
            attempt: AttemptKey {
                build_id: BUILD.into(),
                project_id: PROJECT.into(),
                slice_id: "api".into(),
                attempt_id: aid,
            },
            cwd,
            data_root: case.data.clone(),
            operation_id: id(),
            selection: serde_json::from_value(json!({"profile_id":null,"configuration":{
                "agent_id":AGENT,"model":"selected","options":{(option):"high"}
            }}))
            .unwrap(),
            permission_mode: PermissionMode::FullAccess,
            slice: SliceDeclaration {
                worker: None,
                id: "api".into(),
                project_id: PROJECT.into(),
                title: "Build".into(),
                objective: "Approved fixture only".into(),
                depends_on: vec![],
            },
            specification: serde_json::from_value(json!({"mission_id":MISSION,"revision":1,
                "origin":"user","source_turn_id":null,"content":{"markdown":"spec","projects":[]}}))
            .unwrap(),
            checkpoint: None,
            answer: None,
            follow_up: None,
        };
        let p = Self {
            case,
            h,
            run,
            dir,
            exe,
        };
        p.seal();
        let key = if AGENT == "codex" {
            "OPENAI_API_KEY"
        } else {
            "GEMINI_API_KEY"
        };
        disk::json(
            &p.base().join("worker-auth.json"),
            &json!({(key):"PRIVATE_FIXTURE_ONLY"}),
        )
        .unwrap();
        p
    }
    fn seal(&self) {
        let rec = registry::get(AGENT).unwrap();
        let (rel, integrity, tree) = if AGENT == "codex" {
            (
                "runtime/bin/codex",
                format!("sha256:{}", installation::codex_release::asset().unwrap().1),
                None::<String>,
            )
        } else {
            (
                "antigravity",
                format!("sha256:{}", rec.binary().unwrap().sha256),
                None,
            )
        };
        let hash = if AGENT == "codex" {
            archive::npm_tree_sha(&self.dir.join("runtime")).unwrap()
        } else {
            archive::file_sha(&self.dir.join(rel)).unwrap()
        };
        let active = json!({"op":self.dir.file_name().unwrap().to_str().unwrap(),
            "version":rec.version,"relative":rel,"sha256":hash,
            "integrity":integrity,"npm_tree":tree});
        disk::json(&self.dir.join("receipt.json"), &active).unwrap();
        disk::json(&self.base().join("active.json"), &active).unwrap();
    }
    pub fn drop_native_and_reseal(&self) {
        fs::remove_file(self.dir.join("runtime/bin/codex-code-mode-host")).unwrap();
        self.seal();
    }
    fn base(&self) -> PathBuf {
        self.dir.parent().unwrap().parent().unwrap().into()
    }
    pub async fn provision_saved_key(&self) {
        fs::remove_file(self.base().join("worker-auth.json")).unwrap();
        let provider = if AGENT == "codex" { "openai" } else { "google" };
        crate::worker_credential_fixtures::provision(
            &self.run.data_root,
            &format!("{AGENT}/{provider}"),
            "PRIVATE_FIXTURE_ONLY",
        )
        .await;
    }
    pub fn calls(&self, name: &str) -> usize {
        fs::read_to_string(self.dir.join("calls"))
            .unwrap_or_default()
            .lines()
            .filter(|s| *s == name)
            .count()
    }
    pub fn launched(&self) -> bool {
        self.dir.join("pid").exists()
    }
    pub async fn drive(&self, run: WorkerRun, control: &str) -> Outcome {
        let (tx, mut rx) = mpsc::channel(8);
        let (stop, signal) = watch::channel(false);
        let mut stop = Some(stop);
        let job = tokio::spawn(adapter::managed(self.h.clone())(run, tx, signal));
        let mut text = String::new();
        let mut group = None;
        let mut dispatches = 0;
        let result = timeout(Duration::from_secs(12), async {
            while let Some(event) = rx.recv().await {
                match event {
                    WorkerEvent::Launched(pid, ack) => {
                        assert!(pid > 1 && group.replace(pid).is_none());
                        assert_eq!(unsafe { libc::getpgid(pid as i32) }, pid as i32);
                        assert_eq!(self.calls("initialize"), 0);
                        if control != "deny_launch" {
                            ack.send(()).unwrap();
                        }
                    }
                    WorkerEvent::Dispatch(ack) => {
                        assert!(group.is_some());
                        dispatches += 1;
                        assert_eq!(self.calls("session/prompt") + self.calls("turn/start"), 0);
                        if control != "deny_dispatch" {
                            ack.send(()).unwrap();
                        }
                        if matches!(control, "stop" | "close" | "shutdown") {
                            while !self.dir.join("child").is_file() {
                                sleep(Duration::from_millis(10)).await;
                            }
                            match control {
                                "close" => drop(stop.take()),
                                "shutdown" => {
                                    self.h.0.stop.send_replace(true);
                                }
                                _ => {
                                    stop.as_ref().unwrap().send_replace(true);
                                }
                            }
                        }
                    }
                    WorkerEvent::Text(delta) => text.push_str(&delta),
                    other => panic!("unexpected {other:?}"),
                }
            }
            job.await.unwrap()
        })
        .await
        .expect("bounded process teardown");
        if AGENT == "codex" && group.is_some() {
            assert_eq!(
                worker_scope_proven_empty(&self.run.data_root, &self.run.operation_id).unwrap(),
                Some(true)
            );
        } else if let Some(pid) = group {
            assert_eq!(unsafe { libc::kill(-(pid as i32), 0) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
        assert!(dispatches <= 1);
        assert!(!text.contains("PRIVATE"));
        Outcome {
            result,
            text,
            dispatches,
            group,
        }
    }
    pub async fn success(&self, enforcement: Enforcement) {
        let cap = adapter::capabilities(&self.h);
        assert_eq!(cap.agent_id, AGENT);
        assert!(cap.ready && cap.blocker.is_none());
        assert_eq!(cap.modes.len(), 1);
        assert_eq!(cap.modes[0].mode, Mode::FullAccess);
        assert_eq!(cap.modes[0].enforcement, enforcement);
        assert_eq!(cap.modes[0].pending_action_resume, Resume::NoPendingAction);
        assert!(cap.modes[0].restart_on_change && !self.launched());
        let o = self.drive(self.run.clone(), "normal").await;
        o.result.unwrap();
        assert_eq!(o.text, "visible");
        assert_eq!(o.dispatches, 1);
        assert!(o.group.is_some());
        assert_eq!(
            fs::read_to_string(self.dir.join("cwd")).unwrap(),
            self.run.cwd.to_str().unwrap()
        );
        assert_eq!(
            fs::read_to_string(self.dir.join("op")).unwrap(),
            self.run.operation_id
        );
        assert_eq!(
            git(&self.case.project, &["rev-parse", "HEAD"]),
            self.case.base
        );
        assert!(git(&self.run.cwd, &["status", "--porcelain"]).is_empty());
    }
    pub async fn reject(&self, code: E, dispatch: D) {
        let o = self.drive(self.run.clone(), "normal").await;
        assert_eq!(o.result.unwrap_err(), RunFailure { code, dispatch });
        if dispatch == D::NotDispatched {
            assert_eq!(o.dispatches, 0);
            assert_eq!(self.calls("session/prompt") + self.calls("turn/start"), 0);
        }
    }
}

#[tokio::test]
async fn no_launch_for_invalid_identity_restricted_mode_or_fallback_paths() {
    let p = Peer::new("ok").await;
    for case in [
        "cwd",
        "attempt",
        "operation",
        "provider",
        "checkpoint",
        "mode",
        "option",
        "model",
        "root",
    ] {
        let mut run = p.run.clone();
        match case {
            "cwd" => run.cwd = p.case.project.clone(),
            "attempt" => run.attempt.attempt_id = id(),
            "operation" => run.operation_id = "bad".into(),
            "provider" => run.selection.configuration.agent_id = "pi".into(),
            "checkpoint" => run.checkpoint = Some("resume".into()),
            "mode" => run.permission_mode = PermissionMode::AcceptEdits,
            "option" => {
                run.selection
                    .configuration
                    .options
                    .insert("mode".into(), "auto".into());
            }
            "model" => run.selection.configuration.model = Some("".into()),
            _ => run.data_root = p.case.project.clone(),
        }
        let o = p.drive(run, "normal").await;
        assert_eq!(o.result.unwrap_err().dispatch, D::NotDispatched);
        assert!(o.group.is_none());
    }
    fs::write(&p.exe, "invalid").unwrap();
    if AGENT != "codex" || launch::trusted("codex").is_empty() {
        assert!(!adapter::capabilities(&p.h).ready);
    }
    p.reject(E::Unavailable, D::NotDispatched).await;
    fs::remove_file(p.base().join("active.json")).unwrap();
    p.reject(E::Unavailable, D::NotDispatched).await;
}

#[tokio::test]
async fn both_durable_acknowledgements_precede_prompt() {
    for control in ["deny_launch", "deny_dispatch"] {
        let p = Peer::new("ok").await;
        let o = p.drive(p.run.clone(), control).await;
        let expected = if AGENT == "codex" && control == "deny_dispatch" {
            D::Dispatched
        } else {
            D::NotDispatched
        };
        assert_eq!(o.result.unwrap_err().dispatch, expected);
        assert_eq!(p.calls("session/prompt") + p.calls("turn/start"), 0);
    }
}

#[tokio::test]
async fn no_fallback_for_auth_or_selection_failure() {
    let p = Peer::new("ok").await;
    fs::remove_file(p.base().join("worker-auth.json")).unwrap();
    assert!(adapter::capabilities(&p.h).ready);
    p.reject(E::AuthRequired, D::NotDispatched).await;
    assert!(!p.launched());
    Peer::new("auth")
        .await
        .reject(E::AuthRequired, D::NotDispatched)
        .await;
    for case in ["wrong_model", "wrong_option"] {
        Peer::new(case)
            .await
            .reject(E::UnsupportedConfiguration, D::NotDispatched)
            .await;
    }
}

#[tokio::test]
async fn malformed_eof_and_excess_after_dispatch_are_never_replayed() {
    for case in [
        "malformed",
        "duplicate_field",
        "eof",
        "secret_echo",
        "bad_exit",
    ] {
        Peer::new(case)
            .await
            .reject(E::Protocol, D::Dispatched)
            .await;
    }
    Peer::new("large")
        .await
        .reject(E::ReplyTooLarge, D::Dispatched)
        .await;
}

#[tokio::test]
async fn stop_sender_loss_and_harness_shutdown_reap_both_processes() {
    for control in ["stop", "close", "shutdown"] {
        let p = Peer::new("child").await;
        let o = p.drive(p.run.clone(), control).await;
        assert_eq!(
            o.result.unwrap_err(),
            RunFailure {
                code: E::Cancelled,
                dispatch: D::Dispatched
            }
        );
        // Fake manager owns only the direct peer. Real descendant
        // containment is covered by the systemd scope integration suite.
        for item in ["pid", "child"] {
            if AGENT == "codex" && item == "child" {
                continue;
            }
            let pid = fs::read_to_string(p.dir.join(item))
                .unwrap()
                .parse::<i32>()
                .unwrap();
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        }
    }
}

#[tokio::test]
async fn follow_up_is_one_untrusted_task_with_the_same_policy_and_dispatch_barriers() {
    use crate::worker_execution::{CompletedChatTurn, FollowUp};
    let mut t = Peer::new("chat").await;
    t.run.follow_up = Some(FollowUp {
        message_sequence: 7,
        text: "🦊 unique".into(),
        prior: vec![CompletedChatTurn {
            user: None,
            assistant: "first".into(),
        }],
    });
    let mut blocked = t.run.clone();
    blocked.permission_mode = PermissionMode::AskForApproval;
    let rejected = t.drive(blocked, "normal").await;
    assert_eq!(rejected.result.unwrap_err().dispatch, D::NotDispatched);
    assert!(!t.launched());
    let o = t.drive(t.run.clone(), "normal").await;
    o.result.unwrap();
    assert_eq!(o.text, "visible");
    assert_eq!(o.dispatches, 1);
}

// Only the controlled native peer uses this single-operation manager.
// It never invokes a real system service or claims live conformance.
use process::scopes::{Live, Manager, Receipt};
use std::io;

#[derive(Default)]
struct Scope(std::sync::Mutex<Option<(u32, Live)>>);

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
