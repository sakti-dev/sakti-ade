//! Production Supervisor, disposable real JS helper, real Git directory,
//! SQLite receipts and loopback HTTP. No AI model or credentials required.
#![allow(dead_code, reason = "Mount actual Host code for integration tests")]
include!("../src/main.rs");

mod cases {
    use super::*;
    use harnesses::toolkits::{
        codemode::{
            approvals::{self, ApprovalBroker, ApprovalContext, SlotReleaser},
            roles::CodemodeRole,
            supervisor::{
                DomainDispatcher, RunContext, Supervisor, SupervisorEvents, SupervisorOutcome,
            },
        },
        workspace::paths::{PathPolicy, ProjectMount},
    };
    use lifecycle_contract::PermissionMode as Mode;
    use sakti_protocol::{ApprovalStatus, CodemodeScriptStatus, PendingApprovalCard};
    use serde_json::{Value, json};
    use std::{
        fs,
        future::Future,
        path::PathBuf,
        pin::Pin,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };
    use tokio::{
        sync::{mpsc, watch},
        time::{sleep, timeout},
    };
    type Reply<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
    #[derive(Default)]
    struct Slots(AtomicUsize, AtomicUsize);
    impl SlotReleaser for Slots {
        fn release_for_approval(&self) -> Reply<'_, ()> {
            Box::pin(async {
                self.0.fetch_add(1, Ordering::SeqCst);
            })
        }
        fn reacquire_after_approval(&self) -> Reply<'_, Result<(), String>> {
            Box::pin(async {
                self.1.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        }
    }
    struct Events(mpsc::UnboundedSender<PendingApprovalCard>);
    impl SupervisorEvents for Events {
        fn on_approval_pending(&self, card: PendingApprovalCard, _ordinal: u32) {
            self.0.send(card).unwrap();
        }
    }
    struct Domain(Arc<ApprovalContext>, PathBuf);
    impl DomainDispatcher for Domain {
        fn docs(
            &self,
            _: CodemodeRole,
        ) -> Vec<harnesses::toolkits::codemode::declarations::ToolDoc> {
            use harnesses::toolkits::codemode::catalog::{doc, manage_script_doc, object};
            vec![
                manage_script_doc(),
                doc(
                    "wait_marker",
                    None,
                    "Wait for the fixture marker.",
                    "",
                    "{}",
                    object(""),
                    json!({}),
                ),
            ]
        }
        fn approval_context(&self) -> Option<Arc<ApprovalContext>> {
            Some(self.0.clone())
        }
        fn names(&self, _: CodemodeRole) -> Vec<String> {
            vec!["script.manage".into(), "wait_marker".into()]
        }
        fn dispatch<'a>(
            &'a self,
            _: CodemodeRole,
            n: &'a str,
            _: Value,
            _: watch::Receiver<bool>,
        ) -> Reply<'a, Result<Value, String>> {
            Box::pin(async move {
                if n == "script.manage" {
                    Ok(json!("managed"))
                } else if n == "wait_marker" {
                    timeout(Duration::from_secs(15), async {
                        while !self.1.join("entered-root").is_file() {
                            sleep(Duration::from_millis(10)).await
                        }
                    })
                    .await
                    .map_err(|_| "grandchild did not start")?;
                    Ok(json!(true))
                } else {
                    Err("unsupported".into())
                }
            })
        }
    }
    struct Host {
        tmp: tempfile::TempDir,
        root: PathBuf,
        tree: PathBuf,
        ctx: RunContext,
        sup: Supervisor,
        broker: Arc<ApprovalBroker>,
        cards: mpsc::UnboundedReceiver<PendingApprovalCard>,
        slots: Arc<Slots>,
        server: tokio::task::JoinHandle<()>,
        base: String,
    }
    impl Drop for Host {
        fn drop(&mut self) {
            self.server.abort()
        }
    }
    impl Host {
        async fn new(mode: Mode) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("host");
            let tree = tmp.path().join("checkout");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&tree).unwrap();
            assert!(
                std::process::Command::new("git")
                    .args(["init", "-q"])
                    .current_dir(&tree)
                    .status()
                    .unwrap()
                    .success()
            );
            fs::write(tree.join("known"), "before").unwrap();
            let c = db::open(root.join("host.sqlite3"), db::Policy::ServiceStartup).unwrap();
            db::activity::install(&c).unwrap();
            db::codemode::install(&c).unwrap();
            c.execute_batch("CREATE TABLE mission_delivery_gate(mission_id TEXT PRIMARY KEY,build_id TEXT);
                CREATE TABLE worker_modes(build_id TEXT PRIMARY KEY,mode TEXT); INSERT INTO mission_delivery_gate VALUES('m','b');").unwrap();
            c.execute(
                "INSERT INTO worker_modes VALUES('b',?)",
                [approvals::mode_key(mode)],
            )
            .unwrap();
            let broker = ApprovalBroker::open(root.clone());
            let b = broker.clone();
            let slots: Arc<Slots> = Arc::default();
            let context = Arc::new(ApprovalContext {
                broker: broker.clone(),
                initial_mode: mode,
                mission_id: "m".into(),
                can_switch_mode: true,
                slot_releaser: Some(slots.clone()),
                mode_switcher: Some(Arc::new(move |m| {
                    let b = b.clone();
                    Box::pin(async move { b.commit_switch("m", "b", m, |_| Ok(true)) })
                })),
            });
            let policy = PathPolicy {
                role: CodemodeRole::BuildWorker,
                host_data_dir: root.clone(),
                home_dir: None,
                projects: vec![ProjectMount {
                    project_id: "p".into(),
                    name: "P".into(),
                    worktree_root: tree.clone(),
                    pinned_commit: None,
                }],
                other_registered_project_roots: vec![],
                allowed_external_roots: None,
            };
            let (send, cards) = mpsc::unbounded_channel();
            let ctx = RunContext {
                scope: db::activity::Scope::Worker,
                turn_id: "turn".into(),
                conversation_id: "c".into(),
                policy: Arc::new(policy),
                registry: Arc::default(),
                index: None,
                domain: Some(Arc::new(Domain(context, tree.clone()))),
                events: Arc::new(Events(send)),
            };
            let helper = std::env::var_os("SAKTI_CODEMODE_HELPER_BIN")
                .map(PathBuf::from)
                .and_then(|p| p.canonicalize().ok())
                .or_else(|| {
                    let exe = std::env::current_exe().ok()?;
                    [
                        exe.parent()?.parent()?.join("sakti-codemode-helper"),
                        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                            .join("../../target/debug/sakti-codemode-helper"),
                    ]
                    .into_iter()
                    .find_map(|p| p.canonicalize().ok())
                })
                .expect("build sakti-codemode-helper");
            let sup = Supervisor::with_helper_bin(&root, &helper).unwrap();
            let app = approvals::router(root.clone());
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!(
                "http://{}{}/",
                l.local_addr().unwrap(),
                sakti_protocol::CODEMODE_APPROVALS_PATH
            );
            let server = tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
            Self {
                tmp,
                root,
                tree,
                ctx,
                sup,
                broker,
                cards,
                slots,
                server,
                base,
            }
        }
        fn c(&self) -> rusqlite::Connection {
            db::open(self.root.join("host.sqlite3"), db::Policy::Worker).unwrap()
        }
        fn start(
            &self,
            code: &str,
            ms: u64,
        ) -> (
            watch::Sender<bool>,
            tokio::task::JoinHandle<SupervisorOutcome>,
        ) {
            self.start_in_session(code, ms, None)
        }
        fn start_in_session(
            &self,
            code: &str,
            ms: u64,
            session: Option<&'static str>,
        ) -> (
            watch::Sender<bool>,
            tokio::task::JoinHandle<SupervisorOutcome>,
        ) {
            let (s, rx) = watch::channel(false);
            let sup = self.sup.clone();
            let context = self.ctx.clone();
            let input = json!({"code":code,"timeout_ms":ms});
            (
                s,
                tokio::spawn(async move {
                    sup.execute_traced(context, input, rx, None, true, session)
                        .await
                        .unwrap()
                }),
            )
        }
        async fn card(&mut self) -> PendingApprovalCard {
            timeout(Duration::from_secs(20), self.cards.recv())
                .await
                .unwrap()
                .unwrap()
        }
        async fn post(&self, id: &str, req: Value) -> u16 {
            let r = reqwest::Client::new()
                .post(format!("{}{id}", self.base))
                .header("Content-Type", "application/json")
                .body(req.to_string())
                .send()
                .await
                .unwrap();
            assert_eq!(r.headers()["cache-control"], "no-store");
            r.status().as_u16()
        }
    }
    async fn join(j: tokio::task::JoinHandle<SupervisorOutcome>) -> SupervisorOutcome {
        timeout(Duration::from_secs(30), j).await.unwrap().unwrap()
    }
    #[tokio::test]
    async fn session_approval_reuses_only_the_exact_command_and_working_directory() {
        let mut host = Host::new(Mode::AcceptEdits).await;
        fs::create_dir(host.tree.join("subdir")).unwrap();
        let command = "return await bash({command:'git status --short'}).catch(e=>e.code)";
        let (_keep, job) = host.start_in_session(command, 15000, Some("session-a"));
        let card = host.card().await;
        assert!(card.can_approve_for_session);
        assert_eq!(
            host.post(&card.approval_id, json!({"decision":"approve_for_session"}))
                .await,
            200
        );
        join(job).await;

        host.broker
            .interrupt_conversation(host.ctx.scope, &host.ctx.conversation_id, false);
        host.ctx.turn_id = "next-turn".into();
        let (_keep, repeat) = host.start_in_session(command, 15000, Some("session-a"));
        tokio::select! {
            card = host.cards.recv() => panic!("repeated command requested permission: {card:?}"),
            outcome = join(repeat) => assert_eq!(outcome.status, CodemodeScriptStatus::Completed),
        }
        let different_dir =
            "return await bash({command:'git status --short',cwd:'subdir'}).catch(e=>e.code)";
        let different_command = "return await bash({command:'git status'}).catch(e=>e.code)";
        for (code, session) in [
            (different_dir, "session-a"),
            (different_command, "session-a"),
            (command, "session-b"),
        ] {
            let (_keep, job) = host.start_in_session(code, 15000, Some(session));
            let card = host.card().await;
            assert_eq!(
                host.post(&card.approval_id, json!({"decision":"deny"}))
                    .await,
                200
            );
            assert!(join(job).await.model_text.contains("PermissionDenied"));
        }

        host.broker
            .interrupt_conversation(host.ctx.scope, &host.ctx.conversation_id, true);
        let (_keep, job) = host.start_in_session(command, 15000, Some("session-a"));
        let card = host.card().await;
        assert_eq!(
            host.post(&card.approval_id, json!({"decision":"deny"}))
                .await,
            200
        );
        join(job).await;
    }

    #[tokio::test]
    async fn onboard_approval_resumes_without_a_build_permission_record() {
        let mut h = Host::new(Mode::AcceptEdits).await;
        h.ctx.scope = db::activity::Scope::Onboarding;
        Arc::make_mut(&mut h.ctx.policy).role = CodemodeRole::ProjectOnboarding;
        h.ctx.domain = Some(Arc::new(Domain(
            Arc::new(ApprovalContext {
                broker: h.broker.clone(),
                initial_mode: Mode::AcceptEdits,
                mission_id: "onboarding-mission".into(),
                can_switch_mode: false,
                slot_releaser: None,
                mode_switcher: None,
            }),
            h.tree.clone(),
        )));
        let (_keep, job) = h.start("return await script.manage({action:'status'})", 10000);
        let card = h.card().await;
        assert!(!card.can_switch_mode);
        assert!(!card.can_approve_for_session);
        assert_eq!(
            h.post(&card.approval_id, json!({"decision":"approve_for_session"}))
                .await,
            400
        );
        assert_eq!(
            h.post(&card.approval_id, json!({"decision":"approve_once"}))
                .await,
            200
        );
        let outcome = join(job).await;
        assert_eq!(outcome.status, CodemodeScriptStatus::Completed);
        assert!(outcome.model_text.contains("managed"));
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn fifo_deny_note_resume_without_rerunning_and_pause_both_clocks() {
        let mut h = Host::new(Mode::AskForApproval).await;
        let (_keep,j)=h.start("const r=await Promise.all([write({path:'a',content:'first'}).catch(e=>e.code+':'+e.details.note),write({path:'b',content:'second'})]);return r[0]",2000);
        let a = h.card().await;
        assert_eq!(a.path.as_deref(), Some("a"));
        assert_eq!(a.paused_line, Some(1));
        sleep(Duration::from_millis(2200)).await;
        assert!(h.cards.try_recv().is_err());
        assert_eq!(h.slots.0.load(Ordering::SeqCst), 1);
        assert!(!h.tree.join("a").exists());
        let row: i64 = h
            .c()
            .query_row(
                "SELECT paused_line FROM codemode_runs WHERE script_id=?",
                [&a.script_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(row, 1);
        assert_eq!(
            h.post(
                &a.approval_id,
                json!({"decision":"deny","note":"not this file"})
            )
            .await,
            200
        );
        let b = h.card().await;
        assert_eq!(b.path.as_deref(), Some("b"));
        assert_eq!(b.script_id, a.script_id);
        assert_eq!(
            h.post(&a.approval_id, json!({"decision":"approve_once"}))
                .await,
            409
        );
        assert_eq!(
            h.post(&b.approval_id, json!({"decision":"approve_once"}))
                .await,
            200
        );
        let out = join(j).await;
        assert_eq!(
            out.status,
            CodemodeScriptStatus::Completed,
            "{}",
            out.model_text
        );
        assert!(out.model_text.contains("PermissionDenied:not this file"));
        assert!(!h.tree.join("a").exists());
        assert_eq!(fs::read_to_string(h.tree.join("b")).unwrap(), "second");
        assert_eq!(h.slots.1.load(Ordering::SeqCst), 2);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn switch_is_one_transaction_and_a_still_gated_call_is_presented_again() {
        let mut h = Host::new(Mode::AskForApproval).await;
        let (_keep, j) = h.start("return await script.manage({action:'status'})", 10000);
        let a = h.card().await;
        assert_eq!(
            h.post(
                &a.approval_id,
                json!({"decision":"switch_mode","mode":"invalid"})
            )
            .await,
            400
        );
        assert_eq!(
            h.post(
                &a.approval_id,
                json!({"decision":"switch_mode","mode":"accept_edits"})
            )
            .await,
            200
        );
        let b = h.card().await;
        assert_ne!(a.approval_id, b.approval_id);
        assert_eq!(b.current_mode.as_deref(), Some("accept_edits"));
        assert_eq!(
            h.post(
                &b.approval_id,
                json!({"decision":"switch_mode","mode":"full_access"})
            )
            .await,
            200
        );
        assert!(join(j).await.model_text.contains("managed"));
        assert_eq!(
            h.c()
                .query_row(
                    "SELECT mode FROM worker_modes WHERE build_id='b'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "full_access"
        );
        assert_eq!(
            db::codemode::get_approval(&h.c(), &a.approval_id)
                .unwrap()
                .unwrap()
                .status,
            ApprovalStatus::ModeSwitched
        );
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn external_narrowing_and_restart_never_resume_a_mutation() {
        let mut h = Host::new(Mode::AcceptEdits).await;
        let (_keep,j)=h.start("await write({path:'safe',content:'retained'});await script.manage({action:'status'});await rm({path:'safe'})",15000);
        let a = h.card().await;
        assert_eq!(a.tool_name, "script.manage");
        h.c()
            .execute(
                "UPDATE worker_modes SET mode='ask_for_approval' WHERE build_id='b'",
                [],
            )
            .unwrap();
        // Simulate the narrow SQL-commit -> callback gap. The stale card is
        // already unusable while the in-memory listener still has the old mode.
        assert_eq!(
            h.post(&a.approval_id, json!({"decision":"approve_once"}))
                .await,
            409
        );
        h.broker
            .on_permission_mode_changed("m", Mode::AcceptEdits, Mode::AskForApproval);
        assert_eq!(
            h.post(&a.approval_id, json!({"decision":"approve_once"}))
                .await,
            409
        );
        assert_eq!(join(j).await.status, CodemodeScriptStatus::Aborted);
        assert!(h.tree.join("safe").is_file());
        // Simulate a crash with a persisted card but no process-owned waiter.
        let mut orphan = a;
        orphan.approval_id = uuid::Uuid::new_v4().to_string();
        orphan.status = ApprovalStatus::Pending;
        db::codemode::insert_pending_approval(&h.c(), &orphan).unwrap();
        assert_eq!(
            h.post(&orphan.approval_id, json!({"decision":"approve_once"}))
                .await,
            409
        );
        db::codemode::install(&h.c()).unwrap();
        assert_eq!(
            db::codemode::get_approval(&h.c(), &orphan.approval_id)
                .unwrap()
                .unwrap()
                .status,
            ApprovalStatus::Interrupted
        );
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn broadening_rechecks_queued_calls_and_stale_switch_cannot_repeat() {
        let mut h = Host::new(Mode::AskForApproval).await;
        let (_k, j) = h.start(
            "return await Promise.all(['a','b'].map(path=>write({path,content:'ok'})))",
            15000,
        );
        let card = h.card().await;
        assert_eq!(
            h.post(
                &card.approval_id,
                json!({"decision":"switch_mode","mode":"accept_edits"})
            )
            .await,
            200
        );
        assert_eq!(join(j).await.status, CodemodeScriptStatus::Completed);
        assert_eq!(h.slots.0.load(Ordering::SeqCst), 1);
        for name in ["a", "b"] {
            assert_eq!(fs::read_to_string(h.tree.join(name)).unwrap(), "ok");
        }
        assert_eq!(
            h.post(
                &card.approval_id,
                json!({"decision":"switch_mode","mode":"full_access"})
            )
            .await,
            409
        );
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn narrowing_aborts_a_live_helper_without_any_approval_card() {
        let h = Host::new(Mode::FullAccess).await;
        let (_keep, j) = h.start(
            "await write({path:'entered',content:'yes'}); while(true){}",
            15000,
        );
        timeout(Duration::from_secs(12), async {
            while !h.tree.join("entered").is_file() {
                sleep(Duration::from_millis(10)).await
            }
        })
        .await
        .unwrap();
        h.c()
            .execute(
                "UPDATE worker_modes SET mode='accept_edits' WHERE build_id='b'",
                [],
            )
            .unwrap();
        h.broker
            .on_permission_mode_changed("m", Mode::FullAccess, Mode::AcceptEdits);
        assert_eq!(join(j).await.status, CodemodeScriptStatus::Aborted);
        assert_eq!(
            h.c()
                .query_row("SELECT count(*) FROM codemode_pending_approvals", [], |r| r
                    .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    #[tokio::test]
    async fn malformed_and_unknown_decisions_do_not_mutate_state() {
        let h = Host::new(Mode::AskForApproval).await;
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(h.post(&id, json!({"decision":"approve_once"})).await, 404);
        assert_eq!(h.post("bad", json!({"decision":"deny"})).await, 400);
        assert_eq!(
            h.post(&id, json!({"decision":"approve_once","extra":1}))
                .await,
            400
        );
        let client = reqwest::Client::new();
        let url = format!("{}{id}", h.base);
        assert_eq!(
            client
                .post(&url)
                .header("content-type", "text/plain")
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            415
        );
        assert_eq!(
            client
                .post(&url)
                .header("content-type", "application/json")
                .body("x".repeat(32769))
                .send()
                .await
                .unwrap()
                .status(),
            413
        );
    }
    #[test]
    fn permission_matrix() {
        for tool in [
            "edit",
            "hashline_edit",
            "apply_patch",
            "write",
            "bash",
            "script.manage",
            "read",
            "grep",
            "web_fetch",
        ] {
            assert_eq!(
                approvals::needs_approval(Mode::AskForApproval, tool),
                !matches!(tool, "read" | "grep" | "web_fetch")
            );
            assert_eq!(
                approvals::needs_approval(Mode::AcceptEdits, tool),
                matches!(tool, "bash" | "script.manage")
            );
            assert!(!approvals::needs_approval(Mode::FullAccess, tool));
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "requires a real user-systemd manager, bubblewrap --bind-fd and Nix store shell"]
    async fn shell_namespace_nonzero_overflow_and_background_reaping() {
        let h = Host::new(Mode::FullAccess).await;
        let sentinel = h.root.join("private-sentinel");
        fs::write(&sentinel, "private").unwrap();
        let code = format!(
            "const r=await bash({{command:{}}}); return [r.exit_code,r.truncated,r.overflow_id,r.output.slice(0,64)]",
            json!(format!(
                "test ! -e '{}' && test -z \"$(env | grep -E '^(SAKTI_|OPENAI_|ANTHROPIC_|AWS_|.*_TOKEN=|.*_API_KEY=)')\" || exit 101; test ! -w .git || exit 102; printf 'SANDBOX\\n'; head -c 60000 /dev/zero | tr '\\000' x; printf ending >&2; exit 37",
                sentinel.display()
            ))
        );
        let (_k, j) = h.start(&code, 30000);
        let out = join(j).await;
        assert_eq!(
            out.status,
            CodemodeScriptStatus::Completed,
            "{}",
            out.model_text
        );
        assert!(
            out.model_text.contains("SANDBOX")
                && out.model_text.contains("37")
                && out.model_text.contains("true"),
            "{}",
            out.model_text
        );
        let c = h.c();
        let id: String = c
            .query_row(
                "SELECT artifact_id FROM codemode_overflow_artifacts WHERE script_id=?",
                [&out.script_id],
                |r| r.get(0),
            )
            .unwrap();
        let page = db::codemode::read_overflow_slice(&c, &h.root, &id, 0, 128)
            .unwrap()
            .unwrap();
        assert!(page.total_bytes >= 60000);
        for (tag, body, cancel) in [
            (
                "timeout",
                "await bash({command:\"(printf yes > entered-timeout; sleep 6; touch leak-timeout)& sleep 15\",timeout_ms:3000})",
                false,
            ),
            (
                "cancel",
                "await bash({command:\"(printf yes > entered-cancel; sleep 6; touch leak-cancel)& sleep 15\"})",
                true,
            ),
            (
                "root",
                "const p=bash({command:\"(printf yes > entered-root; sleep 6; touch leak-root)& sleep 15\"});await wait_marker({});return 'root settled'",
                false,
            ),
        ] {
            let (stop, j) = h.start(body, 25000);
            if cancel {
                timeout(Duration::from_secs(15), async {
                    while !h.tree.join("entered-cancel").exists() {
                        sleep(Duration::from_millis(20)).await
                    }
                })
                .await
                .unwrap();
                stop.send_replace(true);
            }
            let _ = join(j).await;
            assert!(h.tree.join(format!("entered-{tag}")).is_file());
            sleep(Duration::from_millis(6200)).await;
            assert!(!h.tree.join(format!("leak-{tag}")).exists());
        }
    }
}
