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
        unified::{LeaderPhase, stamp_sqlx},
    };
    use reylo::sqlx::{self, SqliteConnection};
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
            Self::with_approved_check(n, None).await
        }

        async fn with_approved_check(n: usize, check: Option<&str>) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("private");
            fs::create_dir(&root).unwrap();
            let database = root.join("host.sqlite3");
            fs::File::create(&database).unwrap();
            db::migrate::prepare(&database).await.unwrap();
            let mut c = db::connect_sqlite(&database, db::Policy::ServiceStartup)
                .await
                .unwrap();
            let mut m: Mission = serde_json::from_str(include_str!(
                "../../../tests/fixtures/protocol/mission/mission.json"
            ))
            .unwrap();
            m.projects.truncate(n);
            m.leader_selection.configuration.agent_id = "pi".into();
            m.leader_attempt.status = LeaderAttemptStatus::Completed;
            sqlx::query("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)")
                .bind(&m.proposal_id)
                .bind(uid())
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query("INSERT INTO mission_revisions VALUES(?,1,'{}','[]')")
                .bind(&m.proposal_id)
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) VALUES(?,?,1,?,?,?)")
                .bind(&m.mission_id)
                .bind(&m.proposal_id)
                .bind(&m.conversation_id)
                .bind(json!(m.brief).to_string())
                .bind(serde_json::to_string(&m.leader_selection).unwrap())
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO mission_attempts(attempt_id,mission_id,state) VALUES(?,?,'completed')",
            )
            .bind(&m.leader_attempt.attempt_id)
            .bind(&m.mission_id)
            .execute(&mut c)
            .await
            .unwrap();
            let mut origin = BTreeMap::new();
            for (i, p) in m.projects.iter_mut().enumerate() {
                let tree = tmp.path().join(&p.project_id);
                fs::create_dir(&tree).unwrap();
                git(&tree, &["init", "-q", "-b", "main"]);
                fs::write(tree.join("README"), "pristine\n").unwrap();
                git(&tree, &["add", "README"]);
                if let Some(check) = check {
                    fs::write(tree.join("verify.sh"), check).unwrap();
                    git(&tree, &["add", "verify.sh"]);
                }
                git(&tree, &["commit", "-qm", "base"]);
                p.base_commit = git(&tree, &["rev-parse", "HEAD"]);
                sqlx::query(
                    "INSERT INTO projects(project_id,name,root_path,common_dir) VALUES(?,?,?,?)",
                )
                .bind(&p.project_id)
                .bind(&p.name)
                .bind(tree.to_str().unwrap())
                .bind(tree.join(".git").to_str().unwrap())
                .execute(&mut c)
                .await
                .unwrap();
                sqlx::query("INSERT INTO mission_members VALUES(?,?,?,?)")
                    .bind(&m.mission_id)
                    .bind(i as i64)
                    .bind(&p.project_id)
                    .bind(json!(p).to_string())
                    .execute(&mut c)
                    .await
                    .unwrap();
                origin.insert(p.project_id.clone(), tree);
            }
            drop(c);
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
                .await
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
        async fn db(&self) -> SqliteConnection {
            db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Delivery)
                .await
                .unwrap()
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
            let mut c = self.db().await;
            let st = stamp_sqlx(&mut c, &self.m.mission_id).await.unwrap();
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
            sqlx::query("INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,selection,revision_at_submit,state) VALUES(?1,?2,?1,?3,?4,?5,'running')")
                .bind(&id)
                .bind(&self.m.mission_id)
                .bind(&turn.user_text)
                .bind(serde_json::to_string(&turn.selection).unwrap())
                .bind(i64::from(st.revision))
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query("INSERT INTO specify_operations VALUES(?1,?2,'turn',?3,?1)")
                .bind(&id)
                .bind(&self.m.mission_id)
                .bind(json!({"source":source,"accepted":st,"leader_request":"{}"}).to_string())
                .execute(&mut c)
                .await
                .unwrap();
            if source == "graph" {
                sqlx::query(
                    "INSERT INTO slice_generations(build_id,operation_id,state) VALUES(?,?,'planning')",
                )
                .bind(&st.build)
                .bind(&id)
                .execute(&mut c)
                .await
                .unwrap();
            }
            drop(c);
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
                proposal: Default::default(),
                submit: Default::default(),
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
        async fn finish(&self, c: &CodemodePortConfig) {
            sqlx::query(
                "UPDATE specify_turns SET state='completed',reply='answer' WHERE turn_id=?",
            )
            .bind(&c.turn_id)
            .execute(&mut self.db().await)
            .await
            .unwrap();
        }
        async fn revision(&self) {
            let preview: BuildPreview = serde_json::from_str(include_str!(
                "../../../tests/fixtures/protocol/build/preview.json"
            ))
            .unwrap();
            let mut c = self.db().await;
            sqlx::query("INSERT INTO mission_delivery_gate VALUES(?,1,1,NULL)")
                .bind(&self.m.mission_id)
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query("INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)")
                .bind(&self.m.mission_id)
                .bind(serde_json::to_string(&preview.specification.content).unwrap())
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query("INSERT INTO specify_approvals VALUES(?,1)")
                .bind(&self.m.mission_id)
                .execute(&mut c)
                .await
                .unwrap();
        }
        async fn approve(&self, dirty: bool) -> String {
            self.revision().await;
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
            sqlx::query(
                "INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)",
            )
            .bind(&bid)
            .execute(&mut self.db().await)
            .await
            .unwrap();
            bid
        }
    }
    #[tokio::test]
    #[ignore = "requires the Linux Bubblewrap and Nix verification sandbox"]
    async fn max_parallel_launch_requires_a_checked_freeze_commit_and_can_replay_it() {
        checked_freeze(false).await;
    }

    #[tokio::test]
    #[ignore = "requires the Linux Bubblewrap and Nix verification sandbox"]
    async fn max_parallel_freeze_executes_reviewed_bytes_over_the_pinned_base_file() {
        checked_freeze(true).await;
    }

    async fn checked_freeze(reviewed: bool) {
        let script =
            "IFS= read -r contract < contract.txt && test \"$contract\" = 'Shared response'\n";
        let h =
            Case::with_approved_check(1, Some(if reviewed { "exit 19\n" } else { script })).await;
        let bid = h.approve(false).await;
        let p = &h.m.projects[0];
        let agent = json!({"agent_id":"pi","model":"large","options":{}});
        let id = uid();
        let verify = |depends_on: &[&str]| json!({"kind":"verify","id":"v","title":"Verify","depends_on":depends_on,"agent":agent});
        let slice = |depends_on: &[&str]| {
            json!({"kind":"work_slice","id":"api","title":"API","project_id":p.project_id,
                "depends_on":depends_on,"agent":agent})
        };
        let payload = json!({"submission_id":id,"revision":1,"source_turn_id":uid(),
            "modes":{
                "seq":{"builder":agent,"steps":[{"kind":"todo","id":"api","title":"Build API"},verify(&["api"])]},
                "dag":{"steps":[slice(&[]),verify(&["api"])]},
                "max":{"steps":[
                    {"kind":"contract_freeze","id":"freeze","title":"Freeze","project_id":p.project_id,
                        "depends_on":[],"agent":agent,"summary":"Publish the shared contract"},
                    slice(&["freeze"]),verify(&["api"])
                ]}
            }
        });
        let mut conn = h.db().await;
        sqlx::query("INSERT INTO orchestration_submissions VALUES(?,?,1,?)")
            .bind(&h.m.mission_id)
            .bind(&id)
            .bind(payload.to_string())
            .execute(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO orchestration_approvals VALUES(?,?,1,'max',?)")
            .bind(&h.m.mission_id)
            .bind(&id)
            .bind(uid())
            .execute(&mut conn)
            .await
            .unwrap();
        let mut check = json!({"script": "verify.sh"});
        let digest = if reviewed {
            check["source"] = json!("mission_worktree");
            let digest = builds::git::check_digest(script.as_bytes());
            sqlx::query(
                "INSERT INTO specify_verification_check_snapshots(mission_id,revision,project_id,path,sha256,content)
                 VALUES(?,1,?,'verify.sh',?,?)",
            )
            .bind(&h.m.mission_id)
            .bind(&p.project_id)
            .bind(&digest)
            .bind(script.as_bytes())
            .execute(&mut conn)
            .await
            .unwrap();
            Some(digest)
        } else {
            None
        };
        sqlx::query(
            "UPDATE build_authorizations SET specification=json_set(specification,
                    '$.content.verification_check', json(?)), verification_check_sha256=?
                    WHERE build_id=?",
        )
        .bind(check.to_string())
        .bind(&digest)
        .bind(&bid)
        .execute(&mut conn)
        .await
        .unwrap();
        drop(conn);

        let (config, launch) = h.turn("graph", LeaderPhase::Build).await;
        let payload = r#"{handoffs:[{step_id:"api",objective:"Implement the shared contract.",
            reference_ids:[],todos:[],acceptance_checks:["Check the response"]}]}"#;
        let probe = h.js(&config, &format!(
            "try {{ await orchestration.launch({payload}); }} catch (err) {{ return String(err); }}"
        )).await;
        assert!(
            probe.model_text.contains("contract_freeze_pending"),
            "{}",
            probe.model_text
        );
        assert!(launch.get().is_none());

        let tree = h.tree(0);
        let base = git(&tree, &["rev-parse", "HEAD"]);
        fs::write(tree.join("contract.txt"), "Wrong response\n").unwrap();
        let failure = h
            .js(
                &config,
                r#"
                try { await orchestration.freeze({step_id:"freeze",paths:["contract.txt"]}); }
                catch (err) { return String(err); }
            "#,
            )
            .await;
        assert!(
            failure.model_text.contains("contract_freeze_check_failed"),
            "{}",
            failure.model_text
        );
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), base);

        fs::write(tree.join("contract.txt"), "Shared response\n").unwrap();
        let out = h
            .js(
                &config,
                &format!(
                    r#"
            const args = {{step_id:"freeze",paths:["contract.txt"]}};
            const frozen = await orchestration.freeze(args);
            const replay = await orchestration.freeze(args);
            if (frozen.commit !== replay.commit) throw Error("freeze changed on replay");
            return await orchestration.launch({payload});
        "#
                ),
            )
            .await;
        assert!(out.model_text.contains("staged"), "{}", out.model_text);
        let commit = git(&tree, &["rev-parse", "HEAD"]);
        assert_ne!(commit, base);
        assert_eq!(git(&tree, &["rev-parse", "HEAD^"]), base);
        assert_eq!(
            git(&tree, &["show", "HEAD:contract.txt"]),
            "Shared response"
        );
        assert!(git(&tree, &["status", "--short"]).is_empty());
        builds::leader_graph::settle(&mut h.db().await, &config.turn_id, true, launch.get())
            .await
            .unwrap();
        let graph: String = sqlx::query_scalar(
            "SELECT graph FROM slice_generations WHERE build_id=? AND state='ready'",
        )
        .bind(&bid)
        .fetch_one(&mut h.db().await)
        .await
        .unwrap();
        let graph: Value = serde_json::from_str(&graph).unwrap();
        assert_eq!(graph["slices"][0]["id"], "api");
        assert_eq!(graph["slices"][0]["depends_on"], json!([]));
        let (_keep, stop) = watch::channel(false);
        let mut conn = h.db().await;
        if let Some(digest) = digest {
            let recorded: String = sqlx::query_scalar(
                "SELECT json_extract(o.payload,'$.contract_freeze_checks.freeze.script_sha256')
                 FROM slice_generations g JOIN specify_operations o ON o.result_key=g.operation_id
                 WHERE g.build_id=? AND o.mission_id=? AND o.kind='turn'",
            )
            .bind(&bid)
            .bind(&h.m.mission_id)
            .fetch_one(&mut conn)
            .await
            .unwrap();
            assert_eq!(recorded, digest);
        }
        for (head, expected) in [(base, Err("contract_freeze_invalid")), (commit, Ok(()))] {
            assert_eq!(
                builds::freeze::dispatch_gate(
                    &mut conn,
                    &h.m.mission_id,
                    &bid,
                    &p.project_id,
                    &head,
                    &stop,
                )
                .await,
                expected
            );
        }
    }

    #[tokio::test]
    async fn leader_can_list_workers_in_specify_and_build() {
        let h = Case::new(1).await;
        let list = r#"const page = await worker.list({});
if (!Array.isArray(page.workers) || page.workers.length !== 0) {
    throw Error("expected an empty Worker page: " + JSON.stringify(page));
}
return text(page);"#;
        let (specify, _) = h.turn("human", LeaderPhase::Specify).await;
        h.js(&specify, list).await;
        h.finish(&specify).await;

        h.approve(false).await;
        let (build, _) = h.turn("human", LeaderPhase::Build).await;
        h.js(&build, list).await;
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
                h.js(&c, &format!("return await write({a})")).await;
            }
            h.finish(&c).await;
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
        h.js(&c, "return await read({path:'README'})").await;
        h.finish(&c).await;
        let bid = h.approve(false).await;
        let (b, _) = h.turn("human", LeaderPhase::Build).await;
        h.js(&b, "return 'build'").await;
        h.finish(&b).await;
        let p = &h.m.projects[0];
        let attempt = uid();
        let mut db = h.db().await;
        sqlx::query("INSERT INTO lifecycle_worker_attempts VALUES(?,?, 'A', ?,?,?,'/fixture-worker','1:2','completed',1,'full_access',NULL)")
            .bind(&attempt)
            .bind(&bid)
            .bind(&p.project_id)
            .bind(&p.base_commit)
            .bind(format!("branch-{attempt}"))
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?,'A',?,?)")
            .bind(&bid)
            .bind(&p.project_id)
            .bind(&attempt)
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
            .bind(&attempt)
            .bind(&p.base_commit)
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state,error_code) VALUES(?,?,'A',?,?,'{}','conflict','integration_conflict')")
            .bind(uid())
            .bind(&bid)
            .bind(&p.project_id)
            .bind(&attempt)
            .execute(&mut db)
            .await
            .unwrap();
        let (r, _) = h.turn("human", LeaderPhase::ConflictRecovery).await;
        h.js(&r, "return 'conflict'").await;
        h.finish(&r).await;
        sqlx::query("UPDATE lifecycle_state SET phase='done',version=version+1 WHERE build_id=?")
            .bind(&bid)
            .execute(&mut db)
            .await
            .unwrap();
        let (d, _) = h.turn("human", LeaderPhase::Done).await;
        assert_eq!(c.conversation_id, d.conversation_id);
        assert_eq!(b.conversation_id, r.conversation_id);
        let prior: Vec<String> = sqlx::query_scalar(
            "SELECT prompt FROM specify_turns WHERE mission_id=? AND state='completed'
             AND seq < (SELECT seq FROM specify_turns WHERE turn_id=?) ORDER BY seq",
        )
        .bind(&h.m.mission_id)
        .bind(&d.turn_id)
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert!(
            prior
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .ends_with(&["ask Specify", "ask Build", "ask ConflictRecovery"])
        );
        h.js(&d, "return await read({path:'README'})").await;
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
            let out=h.js(&c,&format!("const g={good}; let rejected=0; for(const invalid of [{{...g,mode:'max',frozen_contracts:[]}},{{...g,slices:g.slices.map(s=>({{...s,depends_on:[s.id]}}))}}]){{try{{await orchestration.launch(invalid)}}catch{{rejected++}}}} if(rejected!==2)throw Error('bad gate');return await orchestration.launch(g)")).await;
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
            let write = h.js(&c, "return await write({path:'held',content:'ok'})");
            tokio::pin!(write);
            // A human can see and decide the card while another operation owns the
            // Mission lock. Only AFTER approval may the write wait on that lock.
            let card = tokio::select! {
                _=&mut write=>panic!("write should be awaiting approval"),
                card=tokio::time::timeout(Duration::from_secs(10),async{
                    loop {
                        if let Some(c) = db::codemode::active_pending_approval_for_turn_sqlx(
                            &mut h.db().await,
                            db::activity::Scope::Specify,
                            &c.turn_id,
                        )
                        .await
                        .unwrap()
                        {
                            break c;
                        }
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
            let file = h.root.join("host.sqlite3");
            db::write_sqlite(&file, db::Policy::Delivery, async |db| {
                builds::leader_graph::settle(db, &c.turn_id, true, launch.get()).await
            })
            .await
            .unwrap();
            let mut db = db::connect_sqlite(&file, db::Policy::Observation)
                .await
                .unwrap();
            assert_eq!(
                reylo::sqlx::query_scalar::<_, String>(
                    "SELECT state FROM slice_generations WHERE build_id=?"
                )
                .bind(bid)
                .fetch_one(&mut db)
                .await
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
            "const r=await script.manage({action:'status'});return r.projects.map(p=>p.id)",
        );
        tokio::pin!(run);
        let id = tokio::select! {
            _=&mut run=>panic!("script status ran without approval"),
            id=tokio::time::timeout(Duration::from_secs(15),async{
                loop {
                    if let Some(card) = db::codemode::active_pending_approval_for_turn_sqlx(
                        &mut h.db().await,
                        db::activity::Scope::Specify,
                        &c.turn_id,
                    )
                    .await
                    .unwrap()
                    {
                        assert_eq!(card.tool_name, "script.manage");
                        break card.approval_id;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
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
        h.finish(&b).await;
        sqlx::query("UPDATE lifecycle_state SET phase='done',version=version+1 WHERE build_id=?")
            .bind(bid)
            .execute(&mut h.db().await)
            .await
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
        let out=h.js(&c,"const x=await read({path:'README'});for(const n of ['write','edit','move','rm','bash','subagent','orchestration']){try{await globalThis[n]({path:'nope',content:'x'});throw Error('authorized '+n)}catch(e){if(String(e).includes('authorized '+n))throw e}}return x.content").await;
        assert!(out.model_text.contains("pristine"));
        assert!(!h.tree(0).join("nope").exists());
    }
}
