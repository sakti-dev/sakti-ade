use builds::db;
use harnesses::catalog;
use lifecycle_contract::{AttemptKey, BuildKey, PermissionMode};
use mission_diff_fixtures::{BUILD, MISSION, PROJECT, git};
use sakti_runtime_contract::{DispatchState, RunErrorCode as E, RunFailure};
use serde_json::json;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use worker_execution::{WorkerEvent, WorkerRun};
use worker_execution_fixtures::{Case, id, start, stop, wait};
use worker_runtime_contract::{Mode, PiRestriction};

mod harnesses {
    pub(crate) use crate::base_harnesses::{
        ProcessTree, WorkerRuntime, WorkerSignal, catalog, pi_configured, pi_wire,
        recover_owned_scopes, toolkits, worker_scope_proven_empty,
    };
    use std::path::{Path, PathBuf};

    // Only this standalone integration test can substitute a local MCP peer.
    pub(crate) mod codedb {
        pub(crate) use crate::base_harnesses::codedb::{SERVER_NAME, WorkerServer};
        use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::Path};

        pub(crate) fn worker_server(root: &Path, cwd: &Path) -> Option<WorkerServer> {
            let command = root.join("harnesses/pi/controlled endpoint");
            if !command.is_file() {
                return crate::base_harnesses::codedb::worker_server(root, cwd);
            }
            let literal = if command.with_file_name("nonutf8").exists() {
                OsString::from_vec(vec![0xff])
            } else {
                OsString::from("opaque $HOME ; literal")
            };
            Some(WorkerServer {
                command,
                args: vec![cwd.as_os_str().to_owned(), literal],
            })
        }
    }

    #[derive(Clone)]
    pub(crate) struct Harnesses(crate::base_harnesses::Harnesses, PathBuf);

    impl std::ops::Deref for Harnesses {
        type Target = crate::base_harnesses::Harnesses;
        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    pub(crate) fn open(path: &Path) -> Result<Harnesses, String> {
        Ok(Harnesses(crate::base_harnesses::open(path)?, path.into()))
    }

    pub(crate) fn worker_pi_runtime(h: &Harnesses) -> Option<WorkerRuntime> {
        if let Some(executable) = std::env::var_os("SAKTI_LIVE_PI_BIN") {
            return Some(WorkerRuntime {
                root: h.1.clone(),
                executable: PathBuf::from(executable).canonicalize().ok()?,
                node: None,
                legacy_entry: None,
            });
        }
        let base = h.1.join("harnesses/pi");
        Some(WorkerRuntime {
            root: h.1.clone(),
            executable: base.join("dist/bundle/cli.js"),
            node: Some(base.join("node")),
            legacy_entry: Some(base.join("dist/bundle/cli.js")),
        })
    }
}

#[tokio::test]
#[ignore = "requires installed native Pi and a configured test model"]
async fn installed_pi_runs_worker_without_acp() {
    let mut fixture = Fixture::new("ok");
    let model = std::env::var("SAKTI_LIVE_PI_MODEL").expect("set a configured Pi model");
    fixture.run.selection.configuration.model = Some(model);
    fixture
        .run
        .selection
        .configuration
        .options
        .insert("thought_level".into(), "off".into());
    assert!(!fixture.base.join("pi-acp").exists());
    fs::write(
        fixture.run.cwd.join("pi-rpc-proof.txt"),
        "native-worker-proof",
    )
    .unwrap();
    let output = fixture.invoke("", None).await.expect("native Pi Worker");
    assert!(!output.trim().is_empty());
}

fn worker_pi_extension() -> &'static str {
    "// controlled hook"
}

fn private(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

struct Fixture {
    f: Case,
    h: harnesses::Harnesses,
    base: PathBuf,
    run: WorkerRun,
}

impl Fixture {
    fn new(case: &str) -> Self {
        let f = Case::for_bridge(&["api"]);
        let aid = f.reserve("api");
        let h = harnesses::open(&f.data).unwrap();
        let base = f.data.join("harnesses/pi");
        fs::create_dir_all(base.join("dist/bundle")).unwrap();
        let python = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("python3"))
            .find(|path| path.is_absolute() && path.is_file())
            .expect("test Python is on PATH");
        let peer = include_str!("worker/peer.py");
        private(&f.data, 0o700);
        private(&base, 0o700);
        let auth = base.join("worker-auth");
        fs::create_dir(&auth).unwrap();
        private(&auth, 0o700);
        let file = auth.join("openai.json");
        fs::write(&file, r#"{"OPENAI_API_KEY":"DUMMY_OPENAI_ONLY"}"#).unwrap();
        private(&file, 0o600);
        // Keep the existing controlled transcript and assert the exact child
        // environment without mutating the test runner's own environment.
        let peer = peer
            .replace("fixture-provider", "openai")
            .replace("args = sys.argv[1:]", r#"args = sys.argv[1:]
assert {k: v for k, v in os.environ.items() if k.endswith("_API_KEY")} == {"OPENAI_API_KEY": "DUMMY_OPENAI_ONLY"}
assert "DUMMY_OPENAI_ONLY" not in " ".join(args)"#)
            .replace("assert not prompted and \"--model\" in args", "assert not prompted")
            .replace("assert args[args.index(\"--model\")+1] == model[\"id\"]",
                     "assert (\"--model\" not in args if case == \"single\" else args[args.index(\"--model\")+1] == model[\"id\"])")
            .replace("if case == \"leak\":", "if case == \"echo-key\": text += os.environ[\"OPENAI_API_KEY\"]\n        if case == \"leak\":");
        let (_, source) = peer.split_once('\n').unwrap();
        let python_peer = format!("#!{}\n{source}", python.display());
        for (file, content) in [
            ("node", python_peer.as_str()),
            ("dist/bundle/cli.js", "// fake native entry"),
        ] {
            fs::write(base.join(file), content).unwrap();
            private(&base.join(file), 0o700);
        }
        fs::write(base.join("case"), case).unwrap();
        fs::write(
            base.join("package.json"),
            json!({"name":"@earendil-works/pi-coding-agent","version":"0.99.0",
                   "bin":{"pi":"dist/bundle/cli.js"}})
            .to_string(),
        )
        .unwrap();
        let run = WorkerRun {
    native_epoch: None,
            build: BuildKey {
                mission_id: MISSION.into(),
                build_id: BUILD.into(),
                spec_revision: 1,
            },
            attempt: AttemptKey {
                build_id: BUILD.into(),
                slice_id: "api".into(),
                project_id: PROJECT.into(),
                attempt_id: aid.clone(),
            },
            data_root: f.data.clone(),
            cwd: f.path(&aid),
            operation_id: id(),
            selection: serde_json::from_value(json!({
                "configuration":{"agent_id":"pi","model":"openai/fixture",
                                 "options":{"thought_level":"high"}},
                "profile_id":null
            }))
            .unwrap(),
            slice: serde_json::from_value(json!({
                "id":"api","project_id":PROJECT,"title":"test","objective":"test","depends_on":[]
            }))
            .unwrap(),
            required_skills: String::new(),
            specification: serde_json::from_value(json!({
                "mission_id":MISSION,"revision":1,"origin":"user","source_turn_id":null,
                "content":{"markdown":"implement tests","projects":[]}
            }))
            .unwrap(),
            permission_mode: PermissionMode::FullAccess,
            answer: None,
            follow_up: None,
            checkpoint: None,
        };
        Self { f, h, base, run }
    }

    fn bridge(&mut self) -> (PiRestriction, UnixListener) {
        self.run.permission_mode = PermissionMode::AskForApproval;
        let parent = self.run.data_root.join("rp");
        let dir = parent.join(&self.run.operation_id);
        fs::create_dir_all(&dir).unwrap();
        private(&parent, 0o700);
        private(&dir, 0o700);
        let socket_path = dir.join("s");
        let listener = UnixListener::bind(&socket_path).unwrap();
        private(&socket_path, 0o600);
        let extension_path = dir.join("hook.mjs");
        fs::write(&extension_path, worker_pi_extension()).unwrap();
        private(&extension_path, 0o600);
        (
            PiRestriction {
                socket_path,
                extension_path,
                secret: "a".repeat(64),
            },
            listener,
        )
    }

    fn commands(&self) -> String {
        fs::read_to_string(self.base.join("commands")).unwrap_or_default()
    }

    async fn invoke(
        &self,
        deny: &str,
        restriction: Option<PiRestriction>,
    ) -> Result<String, RunFailure> {
        let (tx, mut rx) = mpsc::channel(8);
        let (halt, signal) = watch::channel(false);
        let run = pi::run_managed(self.h.clone(), self.run.clone(), tx, signal, restriction);
        let observe = async {
            let mut launched = false;
            let mut sent = false;
            let mut text = String::new();
            let mut stop = Some(halt);
            while let Some(event) = rx.recv().await {
                match event {
                    WorkerEvent::Launched(pid, ack) => {
                        assert!(!launched && pid > 1);
                        assert_eq!(unsafe { libc::getpgid(pid as i32) }, pid as i32);
                        assert!(self.commands().is_empty());
                        if deny != "launch" {
                            ack.send(()).unwrap();
                            launched = true;
                        }
                    }
                    WorkerEvent::Dispatch(ack) => {
                        assert!(launched && !sent);
                        assert!(!self.base.join("sent").exists());
                        if deny != "dispatch" {
                            ack.send(()).unwrap();
                            sent = true;
                        }
                        if matches!(deny, "stop" | "closed") {
                            wait(|| self.base.join("child").exists()).await;
                            let stop = stop.take().unwrap();
                            if deny == "stop" {
                                stop.send_replace(true);
                            }
                        }
                    }
                    WorkerEvent::Text(s) => {
                        assert!(sent);
                        text.push_str(&s);
                    }
                    WorkerEvent::Activity(_) => assert!(sent),
                    _ => panic!("unexpected lifecycle event"),
                }
            }
            assert!(!text.contains("PRIVATE"));
            assert!(!text.contains("DUMMY_"));
            assert!(!text.contains("SAKTI_"));
            assert!(!text.contains(&"a".repeat(64)));
            assert!(!text.contains(self.run.data_root.to_str().unwrap()));
            text
        };
        let (result, text) = tokio::time::timeout(Duration::from_secs(25), async {
            tokio::join!(run, observe)
        })
        .await
        .unwrap();
        if let Ok(home) = fs::read_to_string(self.base.join("home")) {
            assert!(!Path::new(&home).exists());
        }
        result.map(|()| text)
    }
}

#[tokio::test]
async fn real_worker_pump_preserves_git_authority_and_dispatches_once() {
    for case in ["commit", "dirty"] {
        let t = Fixture::new(case);
        t.f.db()
            .execute_batch(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/sql/migrations/startup-worker-activity.sql"
            )))
            .unwrap();
        t.f.db()
            .execute(
                "UPDATE mission_approvals SET selection_json=?",
                [serde_json::to_string(&t.run.selection).unwrap()],
            )
            .unwrap();
        let service = t.f.service(pi::managed(t.h.clone()));
        let pump = start(&service);
        t.f.wait(
            &t.run.attempt.attempt_id,
            if case == "commit" {
                "completed"
            } else {
                "needs_attention"
            },
        )
        .await;
        stop(pump).await;
        assert_eq!(
            t.f.count("lifecycle_completed_attempts"),
            i64::from(case == "commit")
        );
        assert_eq!(git(&t.f.project, &["rev-parse", "HEAD"]), t.f.base);
        assert_eq!(
            fs::read_to_string(t.base.join("sent")).unwrap(),
            t.run.cwd.to_str().unwrap()
        );
        assert_eq!(t.commands().lines().filter(|s| *s == "prompt").count(), 1);
        let activity = t.f.db().query_row(
            "SELECT ordinal,kind,path,status,a.ended_ms>=a.started_ms FROM worker_activity_tools
             JOIN worker_activity_runs a USING(operation_id)",
            [],
            |row| Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?,
                row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, bool>(4)?)),
        ).unwrap();
        assert_eq!(activity, (1, "write".into(), "tracked".into(), "completed".into(), true));
    }
}

#[tokio::test]
async fn visible_only_and_current_executable_required() {
    let t = Fixture::new("ok");
    let cap = pi::capabilities(&t.h);
    assert!(cap.ready);
    assert_eq!(cap.modes.len(), 1);
    assert_eq!(cap.modes[0].mode, Mode::FullAccess);
    assert!(!t.base.join("pid").exists());
    assert_eq!(t.invoke("", None).await.unwrap(), "visible");
    fs::remove_file(t.base.join("node")).unwrap();
    assert!(!pi::capabilities(&t.h).ready);
    assert_eq!(t.invoke("", None).await.unwrap_err().code, E::Unavailable);
    assert_eq!(t.commands().lines().filter(|s| *s == "prompt").count(), 1);
}

#[tokio::test]
async fn invalid_settings_and_unproven_restart_never_launch() {
    for invalid in [
        "cwd",
        "agent",
        "model",
        "option",
        "resume",
        "mode",
        "spec",
        "executable",
    ] {
        let mut t = Fixture::new("ok");
        match invalid {
            "cwd" => t.run.cwd = t.f.project.clone(),
            "agent" => t.run.selection.configuration.agent_id = "other".into(),
            "model" => t.run.selection.configuration.model = Some("without-provider".into()),
            "option" => {
                t.run
                    .selection
                    .configuration
                    .options
                    .insert("model".into(), "other".into());
            }
            "resume" => t.run.checkpoint = Some("unproven".into()),
            "mode" => t.run.permission_mode = PermissionMode::AcceptEdits,
            "spec" => t.run.specification.revision += 1,
            _ => private(&t.base.join("node"), 0o777),
        }
        let failure = t.invoke("", None).await.unwrap_err();
        assert_eq!(failure.dispatch, DispatchState::NotDispatched, "{invalid}");
        assert!(!t.base.join("pid").exists());
    }
}

#[tokio::test]
async fn idle_identity_auth_and_both_durable_acks_gate_prompt() {
    for (case, expected) in [
        ("model", E::UnsupportedConfiguration),
        ("level", E::UnsupportedConfiguration),
        ("auth", E::AuthRequired),
        ("bad-id", E::Protocol),
        ("cwd", E::PolicyUnsupported),
        ("launch", E::Cancelled),
        ("dispatch", E::Cancelled),
    ] {
        let t = Fixture::new(case);
        let failure = t.invoke(case, None).await.unwrap_err();
        assert_eq!(failure.code, expected, "{case}");
        assert_eq!(failure.dispatch, DispatchState::NotDispatched);
        assert!(!t.commands().lines().any(|s| s == "prompt"));
    }
}

#[tokio::test]
async fn an_unknown_or_uncertain_outcome_is_never_replayed() {
    for (case, code) in [
        ("pre-tool", E::Protocol),
        ("queue", E::Protocol),
        ("late", E::Protocol),
        ("eof", E::Protocol),
        ("nonzero", E::Protocol),
        ("switched", E::Protocol),
        ("malformed", E::Protocol),
        ("unknown", E::Protocol),
        ("queued", E::Protocol),
        ("wrong-tool", E::Protocol),
        ("frame", E::ReplyTooLarge),
        ("huge", E::ReplyTooLarge),
        ("failure", E::AuthRequired),
    ] {
        let t = Fixture::new(case);
        let failure = t.invoke("", None).await.unwrap_err();
        assert_eq!(failure.code, code, "{case}");
        assert_eq!(failure.dispatch, DispatchState::Dispatched, "{case}");
        assert_eq!(
            t.commands().lines().filter(|s| *s == "prompt").count(),
            usize::from(!matches!(case, "queue" | "pre-tool"))
        );
    }
}

#[tokio::test]
async fn restricted_launch_needs_exact_private_bridge_and_loaded_hook() {
    for case in [
        "ok",
        "wrong-path",
        "tamper",
        "no-ready",
        "leak",
        "full",
        "secret",
        "symlink",
        "stale",
    ] {
        let mut t = Fixture::new(case);
        let (mut bridge, _listener) = t.bridge();
        match case {
            "wrong-path" => t.run.operation_id = id(),
            "tamper" => fs::write(&bridge.extension_path, "other").unwrap(),
            "full" => t.run.permission_mode = PermissionMode::FullAccess,
            "secret" => bridge.secret.clear(),
            "symlink" => {
                let path = t.base.join("foreign");
                fs::rename(&bridge.extension_path, &path).unwrap();
                std::os::unix::fs::symlink(path, &bridge.extension_path).unwrap();
            }
            "stale" => {
                let stale = bridge.extension_path.with_file_name("ready");
                fs::write(&stale, &t.run.operation_id).unwrap();
                private(&stale, 0o600);
            }
            _ => {}
        }
        let result = t.invoke("", Some(bridge)).await;
        if case == "ok" {
            assert_eq!(result.unwrap(), "visible");
        } else if case == "leak" {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap_err().code, E::PolicyUnsupported, "{case}");
            assert!(!t.base.join("sent").exists());
        }
    }
}

#[tokio::test]
async fn clear_before_abort_reaps_parent_and_descendant_even_on_closed_stop() {
    for reason in ["stop", "closed"] {
        let t = Fixture::new("stop");
        let failure = t.invoke(reason, None).await.unwrap_err();
        assert_eq!(failure.code, E::Cancelled);
        assert_eq!(failure.dispatch, DispatchState::Dispatched);
        assert!(t.commands().ends_with("clear_queue\nabort\n"));
        for file in ["pid", "child"] {
            let pid = fs::read_to_string(t.base.join(file))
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
async fn timeout_precedes_prompt_and_reaps() {
    let t = Fixture::new("timeout");
    let failure = t.invoke("", None).await.unwrap_err();
    assert_eq!(failure.code, E::Timeout);
    assert_eq!(failure.dispatch, DispatchState::NotDispatched);
    assert!(!t.base.join("sent").exists());
}

#[tokio::test]
async fn managed_key_resolution_never_uses_a_fallback_or_retargets() {
    for bad in ["empty", "different", "ambiguous", "unsafe", "unknown"] {
        let mut t = Fixture::new("ok");
        let path = t.base.join("worker-auth/openai.json");
        match bad {
            "empty" => fs::remove_file(path).unwrap(),
            "different" => t.run.selection.configuration.model = Some("google/fixture".into()),
            "unknown" => t.run.selection.configuration.model = Some("other/fixture".into()),
            "ambiguous" => {
                t.run.selection.configuration.model = None;
                let other = t.base.join("worker-auth/google.json");
                fs::write(&other, r#"{"GEMINI_API_KEY":"DUMMY_GOOGLE_ONLY"}"#).unwrap();
                private(&other, 0o600);
            }
            _ => private(&path, 0o644),
        }
        let failure = t.invoke("", None).await.unwrap_err();
        let expected = match bad {
            "ambiguous" => E::UnsupportedConfiguration,
            "unsafe" => E::Unavailable,
            _ => E::AuthRequired,
        };
        assert_eq!(failure.code, expected, "{bad}");
        assert_eq!(failure.dispatch, DispatchState::NotDispatched);
        assert!(!t.base.join("pid").exists());
    }

    let explicit = Fixture::new("ok");
    fs::remove_file(explicit.base.join("worker-auth/openai.json")).unwrap();
    worker_credential_fixtures::provision(
        &explicit.run.data_root,
        "pi/openai",
        "DUMMY_OPENAI_ONLY",
    )
    .await;
    let other = explicit.base.join("worker-auth/google.json");
    fs::write(&other, r#"{"GEMINI_API_KEY":"DUMMY_GOOGLE_ONLY"}"#).unwrap();
    private(&other, 0o600);
    assert_eq!(explicit.invoke("", None).await.unwrap(), "visible");
    let mut single = Fixture::new("single");
    single.run.selection.configuration.model = None;
    assert_eq!(single.invoke("", None).await.unwrap(), "visible");
    let leak = Fixture::new("echo-key");
    let failure = leak.invoke("", None).await.unwrap_err();
    assert_eq!(failure.dispatch, DispatchState::Dispatched);
}

#[tokio::test]
async fn follow_up_is_one_untrusted_task_with_the_same_policy_and_dispatch_barriers() {
    use crate::worker_execution::{CompletedChatTurn, FollowUp};
    let mut t = Fixture::new("chat");
    t.run.follow_up = Some(FollowUp {
        message_sequence: 7,
        text: "🦊 unique".into(),
        prior: vec![CompletedChatTurn {
            user: None,
            assistant: "first".into(),
        }],
    });
    t.run.permission_mode = PermissionMode::AskForApproval;
    let blocked = t.invoke("", None).await.unwrap_err();
    assert_eq!(blocked.dispatch, DispatchState::NotDispatched);
    assert!(!t.base.join("pid").exists());
    t.run.permission_mode = PermissionMode::FullAccess;
    assert_eq!(t.invoke("", None).await.unwrap(), "visible");
    assert_eq!(t.commands().lines().filter(|s| *s == "prompt").count(), 1);
}
