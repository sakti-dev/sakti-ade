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
    use reylo::sqlx::{self, SqliteConnection};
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
    // A controllable effective-policy source at the same port used by Leader
    // takeover. It changes mounts only; Bash still runs through all real
    // admission, approval, receipt, storage, and process boundaries.
    struct MountGrant {
        auth: Arc<ApprovalContext>,
        current_mounts: std::sync::RwLock<Vec<ProjectMount>>,
        takeover: ProjectMount,
    }
    impl DomainDispatcher for MountGrant {
        fn effective_policy(&self, initial: &Arc<PathPolicy>) -> Arc<PathPolicy> {
            let mut p = (**initial).clone();
            p.projects = self.current_mounts.read().unwrap().clone();
            Arc::new(p)
        }
        fn approval_context(&self) -> Option<Arc<ApprovalContext>> {
            Some(self.auth.clone())
        }
        fn names(&self, _: CodemodeRole) -> Vec<String> {
            vec!["fixture_takeover".into()]
        }
        fn docs(
            &self,
            _: CodemodeRole,
        ) -> Vec<harnesses::toolkits::codemode::declarations::ToolDoc> {
            use harnesses::toolkits::codemode::catalog::{doc, object};
            vec![doc(
                "fixture_takeover",
                None,
                "Change fixture mounts.",
                "",
                "{}",
                object(""),
                json!({}),
            )]
        }
        fn dispatch<'a>(
            &'a self,
            _: CodemodeRole,
            name: &'a str,
            _: Value,
            _: watch::Receiver<bool>,
        ) -> Reply<'a, Result<Value, String>> {
            Box::pin(async move {
                if name != "fixture_takeover" {
                    return Err("unknown fixture".into());
                }
                self.current_mounts
                    .write()
                    .unwrap()
                    .push(self.takeover.clone());
                Ok(json!(true))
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
            let mut c = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::ServiceStartup)
                .await
                .unwrap();
            db::activity::install_sqlx(&mut c).await.unwrap();
            db::codemode::install_sqlx(&mut c).await.unwrap();
            sqlx::raw_sql(
                "CREATE TABLE mission_delivery_gate(mission_id TEXT PRIMARY KEY,build_id TEXT);
                 CREATE TABLE worker_modes(build_id TEXT PRIMARY KEY,mode TEXT);
                 INSERT INTO mission_delivery_gate VALUES('m','b');",
            )
            .execute(&mut c)
            .await
            .unwrap();
            sqlx::query("INSERT INTO worker_modes VALUES('b',?)")
                .bind(approvals::mode_key(mode))
                .execute(&mut c)
                .await
                .unwrap();
            drop(c);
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
                    Box::pin(
                        async move { b.commit_switch_sqlx("m", "b", m, async |_| Ok(true)).await },
                    )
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
        fn mount_fixture(&mut self) -> (Arc<MountGrant>, PathBuf, String, String) {
            let second = self.tmp.path().join("second");
            assert!(
                std::process::Command::new("git")
                    .args(["init", "-q"])
                    .arg(&second)
                    .status()
                    .unwrap()
                    .success()
            );
            for (dir, marker) in [(&self.tree, "ALPHA"), (&second, "BRAVO")] {
                fs::create_dir(dir.join("same")).unwrap();
                for (location, d) in [("root", dir.to_path_buf()), ("sub", dir.join("same"))] {
                    fs::write(d.join("sentinel"), format!("{marker}:{location}\n")).unwrap();
                    fs::write(d.join("visits"), "").unwrap();
                    fs::write(d.join("runs"), "").unwrap();
                }
            }
            let original = self.ctx.policy.projects[0].clone();
            let takeover = ProjectMount {
                project_id: "q".into(),
                name: original.name.clone(), // deliberate label collision
                worktree_root: second.clone(),
                pinned_commit: None,
            };
            let grant = Arc::new(MountGrant {
                auth: self
                    .ctx
                    .domain
                    .as_ref()
                    .unwrap()
                    .approval_context()
                    .unwrap(),
                current_mounts: std::sync::RwLock::new(vec![original.clone()]),
                takeover: takeover.clone(),
            });
            self.ctx.scope = db::activity::Scope::Specify;
            let base = Arc::make_mut(&mut self.ctx.policy);
            base.role = CodemodeRole::LeaderBuild;
            let mut expanded = base.clone();
            expanded.projects = vec![original, takeover];
            let dirs = expanded.bash_workdirs();
            assert!(dirs.default_cwd.is_none());
            assert_eq!(dirs.choices.len(), 2);
            let alias = |dir: &std::path::Path| {
                dirs.choices
                    .iter()
                    .find(|d| expanded.resolve_bash_cwd(Some(&d.cwd)).unwrap().1.as_path() == dir)
                    .unwrap()
                    .cwd
                    .clone()
            };
            let a = alias(&self.tree);
            let b = alias(&second);
            assert_ne!(a, b);
            self.ctx.domain = Some(grant.clone());
            (grant, second, a, b)
        }
        async fn script(&self, code: &str) -> String {
            let (_keep, job) = self.start(code, 30_000);
            let out = join(job).await;
            assert_eq!(
                out.status,
                CodemodeScriptStatus::Completed,
                "{}",
                out.model_text
            );
            out.model_text
        }
        async fn c(&self) -> SqliteConnection {
            db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Worker)
                .await
                .unwrap()
        }
        async fn approval_status(&self, id: &str) -> ApprovalStatus {
            let mut c = self.c().await;
            let raw: String = sqlx::query_scalar(
                "SELECT status FROM codemode_pending_approvals WHERE approval_id=?1",
            )
            .bind(id)
            .fetch_one(&mut c)
            .await
            .unwrap();
            ApprovalStatus::parse(&raw).unwrap()
        }
        async fn insert_pending_approval(&self, card: &PendingApprovalCard) {
            assert_eq!(card.status, ApprovalStatus::Pending);
            let mut c = self.c().await;
            sqlx::query(
                "INSERT INTO codemode_pending_approvals(approval_id,scope,conversation_id,turn_id,script_id,
                 tool_name,title,summary,project,command,cwd,path,diff_preview,paused_line,current_mode,
                 can_switch_mode,status,created_ms) VALUES
                 (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,'pending',?17)",
            )
            .bind(&card.approval_id)
            .bind(card.scope.as_str())
            .bind(&card.conversation_id)
            .bind(&card.turn_id)
            .bind(&card.script_id)
            .bind(&card.tool_name)
            .bind(&card.title)
            .bind(&card.summary)
            .bind(&card.project)
            .bind(&card.command)
            .bind(&card.cwd)
            .bind(&card.path)
            .bind(&card.diff_preview)
            .bind(card.paused_line.map(i64::from))
            .bind(&card.current_mode)
            .bind(card.can_switch_mode)
            .bind(i64::try_from(card.created_ms).unwrap())
            .execute(&mut c)
            .await
            .unwrap();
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
            .interrupt_conversation(host.ctx.scope, &host.ctx.conversation_id, false)
            .await;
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
            .interrupt_conversation(host.ctx.scope, &host.ctx.conversation_id, true)
            .await;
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
        sqlx::raw_sql(
            "CREATE TABLE project_onboarding(project_id TEXT PRIMARY KEY,document TEXT NOT NULL);
             CREATE TABLE onboarding_missions(mission_id TEXT PRIMARY KEY,project_id TEXT NOT NULL);
             INSERT INTO onboarding_missions VALUES('onboarding-mission','p');
             INSERT INTO project_onboarding VALUES('p','{\"permission_mode\":\"accept_edits\"}');",
        )
        .execute(&mut h.c().await)
        .await
        .unwrap();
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
        let row: i64 =
            sqlx::query_scalar("SELECT paused_line FROM codemode_runs WHERE script_id=?")
                .bind(&a.script_id)
                .fetch_one(&mut h.c().await)
                .await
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
            sqlx::query_scalar::<_, String>("SELECT mode FROM worker_modes WHERE build_id='b'")
                .fetch_one(&mut h.c().await)
                .await
                .unwrap(),
            "full_access"
        );
        assert_eq!(
            h.approval_status(&a.approval_id).await,
            ApprovalStatus::ModeSwitched
        );
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn external_narrowing_and_restart_never_resume_a_mutation() {
        let mut h = Host::new(Mode::AcceptEdits).await;
        let (_keep,j)=h.start("await write({path:'safe',content:'retained'});await script.manage({action:'status'});await rm({path:'safe'})",15000);
        let a = h.card().await;
        assert_eq!(a.tool_name, "script.manage");
        sqlx::query("UPDATE worker_modes SET mode='ask_for_approval' WHERE build_id='b'")
            .execute(&mut h.c().await)
            .await
            .unwrap();
        // Simulate the narrow SQL-commit -> callback gap. The stale card is
        // already unusable while the in-memory listener still has the old mode.
        assert_eq!(
            h.post(&a.approval_id, json!({"decision":"approve_once"}))
                .await,
            409
        );
        h.broker
            .on_permission_mode_changed("m", Mode::AcceptEdits, Mode::AskForApproval)
            .await;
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
        h.insert_pending_approval(&orphan).await;
        assert_eq!(
            h.post(&orphan.approval_id, json!({"decision":"approve_once"}))
                .await,
            409
        );
        db::codemode::install_sqlx(&mut h.c().await).await.unwrap();
        assert_eq!(
            h.approval_status(&orphan.approval_id).await,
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
        sqlx::query("UPDATE worker_modes SET mode='accept_edits' WHERE build_id='b'")
            .execute(&mut h.c().await)
            .await
            .unwrap();
        h.broker
            .on_permission_mode_changed("m", Mode::FullAccess, Mode::AcceptEdits)
            .await;
        assert_eq!(join(j).await.status, CodemodeScriptStatus::Aborted);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM codemode_pending_approvals")
                .fetch_one(&mut h.c().await)
                .await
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
    // No sandbox launcher is required for these negative cases. A wrong run
    // must not even *offer* the command; registry checks alone are insufficient.
    #[tokio::test]
    async fn invalid_and_stale_targets_never_offer_or_redirect() {
        let mut h = Host::new(Mode::AskForApproval).await;
        let (grant, other, _a, b) = h.mount_fixture();
        grant
            .current_mounts
            .write()
            .unwrap()
            .push(grant.takeover.clone());
        async fn reject(h: &mut Host, args: Value) -> String {
            let body = format!(
                "try {{await bash({args});return 'UNEXPECTED_OK'}} catch(e){{return 'DENIED:'+e.message}}"
            );
            let (_keep, j) = h.start(&body, 10_000);
            tokio::select! {
                card=h.cards.recv()=>panic!("invalid call prompted: {card:?}"),
                out=join(j)=>{
                    assert!(out.model_text.contains("DENIED:") && !out.model_text.contains("UNEXPECTED_OK"), "{}",out.model_text);
                    assert!(!out.model_text.contains(h.tmp.path().to_str().unwrap()));
                    out.model_text
                }
            }
        }
        let command = "printf wrong >> runs";
        let message = reject(&mut h, json!({"command":command})).await;
        assert!(message.contains("/workspace/"), "{message}");
        for args in [
            json!({"command":command,"cwd":"same"}),
            json!({"project":"p","command":command}),
            json!({"id":"not-an-id","cwd":"same"}),
            json!({"id":"not-an-id","command":command}),
        ] {
            reject(&mut h, args).await;
        }
        grant
            .current_mounts
            .write()
            .unwrap()
            .retain(|m| m.project_id == "p");
        reject(&mut h, json!({"command":command,"cwd":format!("{b}/same")})).await;
        grant.current_mounts.write().unwrap().clear();
        let d = h.script("return text(await api('bash'));").await;
        assert!(!d.contains("bash(args:"), "{d}");
        reject(&mut h, json!({"command":command})).await;
        for dir in [&h.tree, &other] {
            for counter in ["runs", "same/runs"] {
                assert_eq!(fs::read(dir.join(counter)).unwrap(), b"");
            }
        }
    }

    #[tokio::test]
    async fn approval_drift_cannot_run_original_command_in_either_worktree() {
        let mut h = Host::new(Mode::AcceptEdits).await;
        let (grant, other, _a, b) = h.mount_fixture();
        grant
            .current_mounts
            .write()
            .unwrap()
            .push(grant.takeover.clone());
        let cwd = format!("{b}/same");
        let args = json!({"command":"printf wrong >> runs", "pipe":"grep FAIL", "cwd":cwd});
        let body = format!("return text(await bash({args}));");
        let (_keep, job) = h.start_in_session(&body, 10_000, Some("drift-session"));
        let card = h.card().await;
        assert_eq!(card.cwd.as_deref(), Some(cwd.as_str()));
        let offered = card.command.as_deref().unwrap();
        assert!(
            offered.contains("printf wrong") && offered.contains("grep FAIL"),
            "{offered}"
        );
        grant
            .current_mounts
            .write()
            .unwrap()
            .retain(|m| m.project_id == "p");
        let status = h
            .post(&card.approval_id, json!({"decision":"approve_once"}))
            .await;
        assert!(matches!(status, 200 | 409), "{status}");
        if status == 409 {
            _keep.send_replace(true);
        }
        let out = join(job).await;
        assert_ne!(
            out.status,
            CodemodeScriptStatus::Completed,
            "{}",
            out.model_text
        );
        for dir in [&h.tree, &other] {
            assert_eq!(fs::read(dir.join("same/runs")).unwrap(), b"");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "requires a real user-systemd manager, bubblewrap --bind-fd and Nix store shell"]
    async fn retained_output_uses_exact_live_worktree_and_never_repeats_original() {
        let mut h = Host::new(Mode::FullAccess).await;
        let (grant, other, a, b) = h.mount_fixture();
        // Before takeover the default root and relative directory resolve to A.
        for (selector, suffix) in [(None, "root"), (Some("same"), "sub")] {
            let mut args = json!({"command":"printf v >> visits; cat sentinel"});
            if let Some(cwd) = selector {
                args["cwd"] = json!(cwd);
            }
            let out = h
                .script(&format!(
                    "const r=await bash({args}); return text(r.output);"
                ))
                .await;
            assert!(
                out.lines().any(|l| l == format!("ALPHA:{suffix}")),
                "{suffix}: {out}"
            );
        }
        let args = json!({"cwd":format!("{b}/same"),"command":"printf x >> runs; cat sentinel; printf 'FAIL needle\nkeep source\n'; exit 1","pipe":"grep FAIL"});
        let script = format!(
            r#"await fixture_takeover({{}});
const doc=await api('bash'); if (!doc.includes({a}) || !doc.includes({b})) throw Error('no offered cwd in discovery');
const alpha=await bash({{cwd:{a}+'/same',command:'printf v >> visits; cat sentinel'}});
if (alpha.exit_code!==0 || alpha.output.trim()!=='ALPHA:sub') throw Error('wrong explicit checkout');
try {{ await bash({{command:'printf wrong >> runs'}}); throw Error('accepted missing cwd'); }}
catch (e) {{ if (!e.message.includes('/workspace/')) throw e; }}
const r=await bash({args});
if(r.exit_code!==1 || r.command_status!=='completed' || r.pipe_exit_code!==0 || r.pipe_status!=='completed'
    || r.output.trim()!=='FAIL needle') throw Error('wrong first receipt');
return text(r);"#,
            a = json!(a),
            b = json!(b)
        );
        let out = h.script(&script).await;
        let id = out
            .lines()
            .find_map(|l| l.strip_prefix("Output ID: "))
            .expect(&out)
            .trim();
        assert!(out.contains(&format!(
            "Search again: await bash({{ id: \"{id}\", pipe: \"grep FAIL\" }})"
        )));
        let source = |args: Value| {
            format!(
                "const r=await bash({args}); if (r.output_id!=={} || r.exit_code!==1 || r.command_status!=='completed') throw Error('identity/outcome changed'); ",
                json!(id)
            )
        };
        h.ctx.turn_id = "filter-two".into();
        let filter = source(json!({"id":id,"pipe":"grep BRAVO"}))
            + "if(r.pipe_exit_code!==0 || r.output.trim()!=='BRAVO:sub') throw Error('wrong repository or saved input');return text(r);";
        let out = h.script(&filter).await;
        assert!(!out.contains("Search again:"));
        h.ctx.turn_id = "filter-three".into();
        let no_match = source(json!({"id":id,"pipe":"grep NO_MATCH"}))
            + "if(r.pipe_exit_code!==1 || r.pipe_status!=='completed' || r.output.trim()!=='') throw Error('no-match lost');return text(r);";
        let out = h.script(&no_match).await;
        assert!(!out.contains("Search again:"));
        let id_only = source(json!({"id":id}))
            + "if(r.pipe_status!=null || r.pipe_exit_code!=null || !r.output.includes('keep source') || !r.output.includes('BRAVO')) throw Error('source lost');return text(r);";
        // Deliberately make the disposable tree non-launchable. An id-only
        // read must require current identity but no process sandbox or shell.
        let socket = std::os::unix::net::UnixListener::bind(other.join("fixture.sock")).unwrap();
        assert!(!h.script(&id_only).await.contains("Search again:"));
        drop(socket);
        fs::remove_file(other.join("fixture.sock")).unwrap();
        for bad in [
            json!({"id":id,"cwd":a}),
            json!({"id":id,"timeout_ms":500}),
            json!({"id":id,"project":"p"}),
        ] {
            let denied = h
                .script(&format!(
                    "try {{await bash({bad}); return 'wrong'}} catch(e){{return 'refused'}}"
                ))
                .await;
            assert!(denied.lines().any(|l| l == "refused"), "{denied}");
        }
        // Count path probes independently of the original process. Root and sub
        // have distinct sentinels so an accidental chdir to the root is visible.
        assert_eq!(fs::read(h.tree.join("visits")).unwrap(), b"v");
        assert_eq!(fs::read(h.tree.join("same/visits")).unwrap(), b"vv");
        for p in [other.join("visits"), other.join("same/visits")] {
            assert_eq!(fs::read(p).unwrap(), b"");
        }
        assert_eq!(fs::read(other.join("same/runs")).unwrap(), b"x");
        for p in [
            h.tree.join("runs"),
            h.tree.join("same/runs"),
            other.join("runs"),
        ] {
            assert_eq!(fs::read(p).unwrap(), b"");
        }
        h.ctx.conversation_id = "foreign".into();
        let probe = format!(
            "try {{await bash({{id:{}}});return 'wrong'}} catch(e){{return 'refused'}}",
            json!(id)
        );
        assert!(h.script(&probe).await.lines().any(|l| l == "refused"));
        h.ctx.conversation_id = "c".into();
        grant
            .current_mounts
            .write()
            .unwrap()
            .retain(|m| m.project_id == "p");
        assert!(h.script(&probe).await.lines().any(|l| l == "refused"));
        let recovery = h
            .script("return text((await bash({command:'cat sentinel',cwd:'same'})).output);")
            .await;
        assert!(recovery.lines().any(|l| l == "ALPHA:sub"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "requires a real user-systemd manager, bubblewrap --bind-fd and Nix store shell"]
    async fn shell_namespace_nonzero_overflow_and_background_reaping() {
        let h = Host::new(Mode::FullAccess).await;
        let sentinel = h.root.join("private-sentinel");
        fs::write(&sentinel, "private").unwrap();
        let code = format!(
            "const r=await bash({{command:{}}}); return text(r.exit_code,r.truncated,r.output_id,r.output.slice(0,64))",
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
        let id = out
            .model_text
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("run-"))
            .expect("saved Output ID");
        let (log, file) =
            db::codemode::bash_output::read_saved(&h.root, h.ctx.scope, &h.ctx.conversation_id, id)
                .await
                .unwrap()
                .expect("finalized original bytes");
        assert_eq!(log.exit_code, Some(37));
        assert!(file.metadata().unwrap().len() >= 60000);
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
