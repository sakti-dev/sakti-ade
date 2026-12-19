//! Credential-free boundary tests. The scripted peer calls the real JS helper;
//! SQLite, Git, approval HTTP, phase guards and the graph gate are production code.
#![allow(
    dead_code,
    reason = "Mount the joined Host to exercise private composition seams"
)]
include!("../src/main.rs");

mod unified_cases {
    use super::*;
    use harnesses::toolkits::codemode::{
        port::CodemodePortConfig,
        supervisor::{Supervisor, SupervisorOutcome},
    };
    use missions::specify::{
        self,
        unified::{LeaderPhase, stamp},
    };
    use rusqlite::{Connection, params};
    use sakti_protocol::{
        BuildPreview, LeaderAttemptStatus, Mission, MissionTurn, MissionTurnOrigin,
        MissionTurnStatus,
    };
    use sakti_runtime_contract::{RunPurpose, RunRequest};
    use serde_json::{Value, json};
    use std::{
        collections::BTreeMap,
        fs,
        path::{Path, PathBuf},
        process::Command,
        sync::{Arc, OnceLock},
        time::Duration,
    };
    use tokio::sync::watch;
    async fn value(response: reqwest::Response) -> Value {
        serde_json::from_slice(&response.error_for_status().unwrap().bytes().await.unwrap())
            .unwrap()
    }
    fn uid() -> String {
        uuid::Uuid::new_v4().to_string()
    }
    fn git(p: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@localhost",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(p)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().into()
    }
    fn helper() -> PathBuf {
        std::env::var_os("SAKTI_CODEMODE_HELPER_BIN")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::current_exe()
                    .ok()?
                    .parent()?
                    .parent()
                    .map(|d| d.join("sakti-codemode-helper"))
                    .filter(|p| p.is_file())
            })
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/debug/sakti-codemode-helper")
            })
            .canonicalize()
            .expect("build the real helper before running")
    }
    struct Case {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        m: Mission,
        builds: Arc<builds::Builds>,
        host: harnesses::Harnesses,
        origin: BTreeMap<String, PathBuf>,
        url: String,
        server: tokio::task::JoinHandle<()>,
        sup: Supervisor,
    }
    impl Drop for Case {
        fn drop(&mut self) {
            self.server.abort()
        }
    }
    impl Case {
        async fn new(n: usize) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("private");
            fs::create_dir(&root).unwrap();
            let mut c = Connection::open(root.join("host.sqlite3")).unwrap();
            let tx = c.transaction().unwrap();
            db::plan::migrate(&tx).unwrap();
            tx.commit().unwrap();
            db::migrate_services(&root).unwrap();
            db::activity::install(&c).unwrap();
            db::codemode::install(&c).unwrap();
            let mut m: Mission = serde_json::from_str(include_str!(
                "../../../tests/fixtures/protocol/mission/mission.json"
            ))
            .unwrap();
            m.projects.truncate(n);
            m.leader_selection.configuration.agent_id = "pi".into();
            m.leader_attempt.status = LeaderAttemptStatus::Completed;
            c.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)",params![m.proposal_id,uid()]).unwrap();
            c.execute(
                "INSERT INTO mission_revisions VALUES(?,1,'{}','[]')",
                [&m.proposal_id],
            )
            .unwrap();
            c.execute("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) VALUES(?,?,1,?,?,?)",params![m.mission_id,m.proposal_id,m.conversation_id,json!(m.brief).to_string(),serde_json::to_string(&m.leader_selection).unwrap()]).unwrap();
            c.execute(
                "INSERT INTO mission_attempts(attempt_id,mission_id,state) VALUES(?,?,'completed')",
                params![m.leader_attempt.attempt_id, m.mission_id],
            )
            .unwrap();
            let mut origin = BTreeMap::new();
            for (i, p) in m.projects.iter_mut().enumerate() {
                let tree = tmp.path().join(&p.project_id);
                fs::create_dir(&tree).unwrap();
                git(&tree, &["init", "-q", "-b", "main"]);
                fs::write(tree.join("README"), "pristine\n").unwrap();
                git(&tree, &["add", "README"]);
                git(&tree, &["commit", "-qm", "base"]);
                p.base_commit = git(&tree, &["rev-parse", "HEAD"]);
                c.execute(
                    "INSERT INTO projects(project_id,name,root_path,common_dir) VALUES(?,?,?,?)",
                    params![
                        p.project_id,
                        p.name,
                        tree.to_str().unwrap(),
                        tree.join(".git").to_str().unwrap()
                    ],
                )
                .unwrap();
                c.execute(
                    "INSERT INTO mission_members VALUES(?,?,?,?)",
                    params![m.mission_id, i as i64, p.project_id, json!(p).to_string()],
                )
                .unwrap();
                origin.insert(p.project_id.clone(), tree);
            }
            let preview: BuildPreview = serde_json::from_str(include_str!(
                "../../../tests/fixtures/protocol/build/preview.json"
            ))
            .unwrap();
            let mission = m.clone();
            let locations = origin.clone();
            let builds = Arc::new(
                builds::open(
                    &root,
                    builds::Ports {
                        mission: Arc::new(move |_| {
                            let m = mission.clone();
                            Box::pin(async { Ok(m) })
                        }),
                        project_location: Arc::new(move |id| {
                            let loc = locations.get(&id).cloned();
                            Box::pin(async { loc.ok_or("unknown_project".into()) })
                        }),
                        approved_spec: Arc::new(move |_, _| {
                            let s = preview.specification.clone();
                            Box::pin(async { Ok(Some(s)) })
                        }),
                    },
                )
                .unwrap(),
            );
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!(
                "http://{}/v1/missions/{}",
                l.local_addr().unwrap(),
                m.mission_id
            );
            let router = builds::router((*builds).clone()).merge(
                harnesses::toolkits::codemode::approvals::router(root.clone()),
            );
            let server = tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
            let host = harnesses::open(&root).unwrap();
            let sup = Supervisor::with_helper_bin(&root, &helper()).unwrap();
            Self {
                _tmp: tmp,
                root,
                m,
                origin,
                builds,
                host,
                url,
                server,
                sup,
            }
        }
        fn db(&self) -> Connection {
            Connection::open(self.root.join("host.sqlite3")).unwrap()
        }
        fn tree(&self, i: usize) -> PathBuf {
            self.root
                .join("missions")
                .join(&self.m.mission_id)
                .join("worktrees")
                .join(&self.m.projects[i].project_id)
        }
        async fn turn(
            &self,
            source: &str,
            phase: LeaderPhase,
        ) -> (CodemodePortConfig, Arc<OnceLock<Value>>) {
            let id = uid();
            let c = self.db();
            let st = stamp(&c, &self.m.mission_id).unwrap();
            assert_eq!(st.phase, phase);
            let turn = MissionTurn {
                turn_id: id.clone(),
                request_id: Some(id.clone()),
                origin: MissionTurnOrigin::Message,
                user_text: format!("ask {phase:?}"),
                assistant_text: String::new(),
                activity: None,
                selection: self.m.leader_selection.clone(),
                status: MissionTurnStatus::Running,
                error_code: None,
            };
            c.execute("INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state) VALUES(?1,?2,?1,?3,?4,?5,'running')",params![id,self.m.mission_id,turn.user_text,serde_json::to_string(&turn.selection).unwrap(),st.revision]).unwrap();
            c.execute(
                "INSERT INTO specify_operations VALUES(?1,?2,'turn',?3,?1)",
                params![
                    id,
                    self.m.mission_id,
                    json!({"source":source,"accepted":st,"leader_request":"{}"}).to_string()
                ],
            )
            .unwrap();
            if source == "graph" {
                c.execute("INSERT INTO slice_generations(build_id,operation_id,state) VALUES(?,?,'planning')",params![st.build,id]).unwrap();
            }
            let request = RunRequest {
                attempt_id: id.clone(),
                selection: turn.selection.clone(),
                data_dir: self.root.clone(),
                cwd: self.root.join("specify-runtime"),
                purpose: RunPurpose::Specify,
                instructions: String::new(),
                history: vec![],
                prompt: turn.user_text.clone(),
            };
            let launch = Arc::new(OnceLock::new());
            let t = specify::UnifiedTurn {
                mission: self.m.clone(),
                turn,
                request,
                revision: st.revision,
                validate: Arc::new(|_| false),
                references: Default::default(),
                review: Default::default(),
                draft: Default::default(),
                launch: launch.clone(),
            };
            let (config, _) = services::leader_bindings::config(
                self.host.clone(),
                self.builds.clone(),
                Arc::new(|s| Box::pin(async move { Ok(s) })),
                t,
                Default::default(),
                self.sup.clone(),
            )
            .await
            .unwrap();
            (config, launch)
        }
        async fn js(&self, c: &CodemodePortConfig, code: &str) -> SupervisorOutcome {
            let (_keep, stop) = watch::channel(false);
            let out = self
                .sup
                .execute(c.context(), json!({"code":code}), stop)
                .await
                .unwrap();
            assert_eq!(
                out.status,
                sakti_protocol::CodemodeScriptStatus::Completed,
                "{}",
                out.model_text
            );
            out
        }
        fn finish(&self, c: &CodemodePortConfig) {
            self.db()
                .execute(
                    "UPDATE specify_turns SET state='completed',reply='answer' WHERE turn_id=?",
                    [&c.turn_id],
                )
                .unwrap();
        }
        fn revision(&self) {
            let preview: BuildPreview = serde_json::from_str(include_str!(
                "../../../tests/fixtures/protocol/build/preview.json"
            ))
            .unwrap();
            let c = self.db();
            c.execute(
                "INSERT INTO mission_delivery_gate VALUES(?,1,1,NULL)",
                [&self.m.mission_id],
            )
            .unwrap();
            c.execute(
                "INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)",
                params![
                    self.m.mission_id,
                    serde_json::to_string(&preview.specification.content).unwrap()
                ],
            )
            .unwrap();
            c.execute(
                "INSERT INTO specify_approvals VALUES(?,1)",
                [&self.m.mission_id],
            )
            .unwrap();
        }
        async fn approve(&self, dirty: bool) -> String {
            self.revision();
            let client = reqwest::Client::new();
            let preview = value(
                client
                    .get(format!("{}/build-preview", self.url))
                    .send()
                    .await
                    .unwrap(),
            )
            .await;
            let mut approval = json!({"request_id":uid(),"specification_revision":1,"projects":preview["projects"]});
            if dirty {
                assert_eq!(
                    client
                        .post(format!("{}/build", self.url))
                        .header("content-type", "application/json")
                        .body(approval.to_string())
                        .send()
                        .await
                        .unwrap()
                        .status(),
                    409
                );
                approval["specify_commits"] = preview["specify_commits"].clone();
            }
            let b = value(
                client
                    .post(format!("{}/build", self.url))
                    .header("content-type", "application/json")
                    .body(approval.to_string())
                    .send()
                    .await
                    .unwrap(),
            )
            .await;
            let bid = b["build_id"].as_str().unwrap().to_owned();
            let stop = watch::channel(false);
            let builds = self.builds.clone();
            let worker = tokio::spawn(async move { builds.run_pending(stop.1).await });
            tokio::time::timeout(Duration::from_secs(30), async {
                loop {
                    let status = self
                        .builds
                        .current(self.m.mission_id.clone())
                        .await
                        .unwrap()
                        .unwrap();
                    assert_ne!(
                        status.status,
                        sakti_protocol::BuildPreparationStatus::Failed,
                        "{status:?}"
                    );
                    if status.status == sakti_protocol::BuildPreparationStatus::Ready {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
            })
            .await
            .unwrap();
            stop.0.send(true).unwrap();
            worker.await.unwrap().unwrap();
            self.db().execute("INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",[&bid]).unwrap();
            bid
        }
    }
    #[tokio::test]
    async fn rev_zero_changes_and_reviewed_reuse_one_and_two_projects() {
        for n in [1, 2] {
            let h = Case::new(n).await;
            let (c, _) = h.turn("human", LeaderPhase::Specify).await;
            let mut stamps = vec![];
            for (i, p) in h.m.projects.iter().enumerate() {
                stamps.push(builds::git::stamp(&h.tree(i)).unwrap());
                let f = if i == 0 {
                    "docs/spec.md"
                } else {
                    "GLOSSARY.md"
                };
                let a = json!({"project":p.project_id,"path":f,"content":"reviewed bytes\n"});
                h.js(&c, &format!("return await tools.write({a})")).await;
            }
            h.finish(&c);
            let changes = value(
                reqwest::get(format!("{}/specification/changes", h.url))
                    .await
                    .unwrap(),
            )
            .await;
            assert_eq!(changes["changes"].as_array().unwrap().len(), n);
            assert!(changes.to_string().contains("docs/spec.md"));
            if n == 2 {
                assert!(changes.to_string().contains("GLOSSARY.md"))
            }
            h.approve(true).await;
            for (i, p) in h.m.projects.iter().enumerate() {
                let path = h.tree(i);
                let f = if i == 0 {
                    "docs/spec.md"
                } else {
                    "GLOSSARY.md"
                };
                assert_eq!(
                    fs::read_to_string(path.join(f)).unwrap(),
                    "reviewed bytes\n"
                );
                assert_eq!(builds::git::stamp(&path).unwrap(), stamps[i]);
                assert_eq!(
                    git(&path, &["show", &format!("HEAD:{f}")]),
                    "reviewed bytes"
                );
                assert_eq!(
                    git(&h.origin[&p.project_id], &["rev-parse", "HEAD"]),
                    p.base_commit
                );
            }
        }
    }
    #[tokio::test]
    async fn specify_build_conflict_done_share_conversation_and_order() {
        let h = Case::new(1).await;
        let (c, _) = h.turn("human", LeaderPhase::Specify).await;
        h.js(&c, "return await tools.read({path:'README'})").await;
        h.finish(&c);
        let bid = h.approve(false).await;
        let (b, _) = h.turn("human", LeaderPhase::Build).await;
        h.js(&b, "return 'build'").await;
        h.finish(&b);
        let p = &h.m.projects[0];
        let attempt = uid();
        let db = h.db();
        db.execute("INSERT INTO lifecycle_worker_attempts VALUES(?,?, 'A', ?,?,?,'/fixture-worker','1:2','completed',1,'full_access',NULL)",params![attempt,bid,p.project_id,p.base_commit,format!("branch-{attempt}")]).unwrap();
        db.execute(
            "INSERT INTO lifecycle_current_workers VALUES(?,'A',?,?)",
            params![bid, p.project_id, attempt],
        )
        .unwrap();
        db.execute(
            "INSERT INTO lifecycle_completed_attempts VALUES(?,?)",
            params![attempt, p.base_commit],
        )
        .unwrap();
        db.execute("INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state,error_code) VALUES(?,?,'A',?,?,'{}','conflict','integration_conflict')",params![uid(),bid,p.project_id,attempt]).unwrap();
        let (r, _) = h.turn("human", LeaderPhase::ConflictRecovery).await;
        h.js(&r, "return 'conflict'").await;
        h.finish(&r);
        db.execute(
            "UPDATE lifecycle_state SET phase='done',version=version+1 WHERE build_id=?",
            [&bid],
        )
        .unwrap();
        let (d, _) = h.turn("human", LeaderPhase::Done).await;
        assert_eq!(c.conversation_id, d.conversation_id);
        assert_eq!(b.conversation_id, r.conversation_id);
        let prior = specify::unified_history_for_test(&db, &h.m, &d.turn_id).unwrap();
        let prior = prior.iter().map(|e| e.user.as_str()).collect::<Vec<_>>();
        assert!(prior.ends_with(&["ask Specify", "ask Build", "ask ConflictRecovery"]));
        h.js(&d, "return await tools.read({path:'README'})").await;
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn gate_rejections_are_recoverable_and_build_write_waits_for_merge_lock() {
        for mode in ["seq", "dag", "max"] {
            let h = Case::new(1).await;
            let bid = h.approve(false).await;
            let (c, launch) = h.turn("graph", LeaderPhase::Build).await;
            let p = &h.m.projects[0];
            let row = |id: &str| json!({"id":id,"title":id,"objective":"objective","project_id":p.project_id,"depends_on":[]});
            let good =
                json!({"mode":mode,"slices":[row("a"),row("b")],"frozen_contracts":["API v1"]});
            let out=h.js(&c,&format!("const g={good}; let rejected=0; for(const invalid of [{{...g,mode:'max',frozen_contracts:[]}},{{...g,slices:g.slices.map(s=>({{...s,depends_on:[s.id]}}))}}]){{try{{await tools.launch_workers(invalid)}}catch{{rejected++}}}} if(rejected!==2)throw Error('bad gate');return await tools.launch_workers(g)")).await;
            assert!(out.model_text.contains("staged"));
            let staged = launch.get().unwrap();
            assert_eq!(
                staged["slices"][1]["depends_on"],
                if mode == "seq" {
                    json!(["a"])
                } else {
                    json!([])
                }
            );
            let lock = h.builds.merge_lock(&h.m.mission_id).lock_owned().await;
            let write = h.js(&c, "return await tools.write({path:'held',content:'ok'})");
            tokio::pin!(write);
            // A human can see and decide the card while another operation owns the
            // Mission lock. Only AFTER approval may the write wait on that lock.
            let card = tokio::select! {
                _=&mut write=>panic!("write should be awaiting approval"),
                card=tokio::time::timeout(Duration::from_secs(10),async{
                    loop {
                        if let Some(c)=db::codemode::active_pending_approval_for_turn(
                            &h.db(),db::activity::Scope::Specify,&c.turn_id).unwrap(){break c}
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })=>card.unwrap()
            };
            let base = h.url.split("/v1/missions/").next().unwrap();
            let accepted = reqwest::Client::new()
                .post(format!("{base}/v1/codemode/approvals/{}", card.approval_id))
                .header("content-type", "application/json")
                .body(r#"{"decision":"approve_once"}"#)
                .send()
                .await
                .unwrap();
            assert_eq!(accepted.status(), 200);
            assert!(
                tokio::time::timeout(Duration::from_millis(120), &mut write)
                    .await
                    .is_err()
            );
            assert!(!h.tree(0).join("held").exists());
            drop(lock);
            write.await;
            let db = h.db();
            let tx = db.unchecked_transaction().unwrap();
            builds::leader_graph::settle(&tx, &c.turn_id, true, launch.get()).unwrap();
            tx.commit().unwrap();
            assert_eq!(
                db.query_row(
                    "SELECT state FROM slice_generations WHERE build_id=?",
                    [bid],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "ready"
            );
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn script_status_uses_the_real_leader_grant_and_waits_for_approval_before_locking() {
        let h = Case::new(1).await;
        h.approve(false).await;
        let (c, _) = h.turn("human", LeaderPhase::Build).await;
        let lock = h.builds.merge_lock(&h.m.mission_id).lock_owned().await;
        let run = h.js(
            &c,
            "const r=await tools.manage_script({action:'status'});return r.projects.map(p=>p.id)",
        );
        tokio::pin!(run);
        let id = tokio::select! {
            _=&mut run=>panic!("script status ran without approval"),
            id=tokio::time::timeout(Duration::from_secs(15),async{
                loop{if let Some(card)=db::codemode::active_pending_approval_for_turn(&h.db(),db::activity::Scope::Specify,&c.turn_id).unwrap(){
                    assert_eq!(card.tool_name,"manage_script");break card.approval_id
                } tokio::time::sleep(Duration::from_millis(10)).await;}
            })=>id.unwrap()
        };
        let base = h.url.split("/v1/missions/").next().unwrap();
        let res = reqwest::Client::new()
            .post(format!("{base}/v1/codemode/approvals/{id}"))
            .header("content-type", "application/json")
            .body(r#"{"decision":"approve_once"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        assert!(
            tokio::time::timeout(Duration::from_millis(120), &mut run)
                .await
                .is_err()
        );
        drop(lock);
        assert!(run.await.model_text.contains(&h.m.projects[0].project_id));
    }
    #[tokio::test]
    async fn done_reads_only_and_stale_writer_loses_lease() {
        let h = Case::new(1).await;
        let bid = h.approve(false).await;
        let (b, _) = h.turn("human", LeaderPhase::Build).await;
        h.finish(&b);
        h.db()
            .execute(
                "UPDATE lifecycle_state SET phase='done',version=version+1 WHERE build_id=?",
                [bid],
            )
            .unwrap();
        let (_keep, signal) = watch::channel(false);
        assert!(
            b.domain
                .as_ref()
                .unwrap()
                .core_write_guard(signal)
                .await
                .is_err()
        );
        let (c, _) = h.turn("human", LeaderPhase::Done).await;
        let out=h.js(&c,"const x=await tools.read({path:'README'});for(const n of ['write','edit','move','rm','bash','subagent','launch_workers']){try{await tools[n]({path:'nope',content:'x'});throw Error('authorized '+n)}catch(e){if(String(e).includes('authorized '+n))throw e}}return x.content").await;
        assert!(out.model_text.contains("pristine"));
        assert!(!h.tree(0).join("nope").exists());
    }
}
