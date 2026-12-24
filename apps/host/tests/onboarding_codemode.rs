//! Run with the real helper; no remote provider, API key, network service or user repo.
#![allow(
    dead_code,
    unused_imports,
    reason = "Mount the complete Host composition (including sibling Wave 3 role modules)"
)]
include!("../src/main.rs");

mod cases {
    use crate::{db, onboarding::fixture, projects};
    use reqwest::{Client, StatusCode};
    use reylo::sqlx::{self, SqliteConnection};
    use serde_json::{Value, json};
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
        sync::{Arc, Mutex},
        time::Duration,
    };
    use tokio::{net::TcpListener, sync::watch, task::JoinHandle};
    use uuid::Uuid;

    fn git(path: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim_end().into()
    }
    fn helper() -> PathBuf {
        if let Some(path) = std::env::var_os("SAKTI_CODEMODE_HELPER_BIN") {
            return PathBuf::from(path).canonicalize().unwrap();
        }
        let exe = std::env::current_exe().unwrap();
        [
            exe.parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("sakti-codemode-helper"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/debug/sakti-codemode-helper"),
        ]
        .into_iter()
        .find_map(|p| p.canonicalize().ok())
        .expect("build sakti-codemode-helper or set SAKTI_CODEMODE_HELPER_BIN")
    }

    struct App {
        _dir: tempfile::TempDir,
        root: PathBuf,
        repo: PathBuf,
        id: String,
        url: String,
        driver: fixture::Driver,
        client: Client,
        server: JoinHandle<()>,
        _stop: watch::Sender<bool>,
    }
    impl App {
        async fn serve(
            root: &Path,
            driver: fixture::Driver,
            id: &str,
        ) -> (String, JoinHandle<()>, watch::Sender<bool>) {
            let (stop, rx) = watch::channel(false);
            let router = fixture::router(root.into(), driver, rx)
                .await
                .merge(crate::missions::diffs::router(root.into()))
                .merge(crate::harnesses::toolkits::codemode::approvals::router(
                    root.into(),
                ));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!(
                "http://{}/v1/projects/{id}/onboarding",
                listener.local_addr().unwrap()
            );
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            (url, server, stop)
        }
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("host");
            let repo = dir.path().join("project");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&repo).unwrap();
            git(&repo, &["init", "-q", "-b", "main"]);
            git(&repo, &["config", "user.name", "Fixture"]);
            git(&repo, &["config", "user.email", "fixture@example.invalid"]);
            fs::write(repo.join("big.txt"), "0123456789abcdef\n".repeat(3012)).unwrap();
            fs::write(repo.join("AGENTS.md"), "Initial\n").unwrap();
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "-qm", "baseline"]);
            let id = Uuid::new_v4().to_string();
            let database = root.join("host.sqlite3");
            fs::File::create_new(&database).unwrap();
            db::migrate::prepare(&database).await.unwrap();
            let mut c = db::connect_sqlite(&database, db::Policy::Delivery)
                .await
                .unwrap();
            let checkout = projects::git::checkout(&repo).unwrap();
            sqlx::query("INSERT INTO projects VALUES (?1,'Fixture',?2,?3)")
                .bind(&id)
                .bind(repo.to_str().unwrap())
                .bind(checkout.common_dir.to_str().unwrap())
                .execute(&mut c)
                .await
                .unwrap();
            let skill = Uuid::new_v4().to_string();
            let skill_dir = root.join("skills").join(&skill);
            fs::create_dir_all(&skill_dir).unwrap();
            fs::write(
                skill_dir.join("SKILL.md"),
                "---\nname: tdd\ndescription: Test first.\n---\nWrite a failing test.",
            )
            .unwrap();
            sqlx::query("INSERT INTO managed_skills VALUES (?1,'unit/fixture','tdd','TDD',1)")
                .bind(skill)
                .execute(&mut c)
                .await
                .unwrap();
            drop(c);
            let driver = fixture::Driver {
                helper: helper(),
                scripts: Arc::default(),
                prompts: Arc::new(Mutex::new(vec![])),
            };
            let (url, server, stop) = Self::serve(&root, driver.clone(), &id).await;
            Self {
                _dir: dir,
                root,
                repo,
                id,
                url,
                driver,
                client: Client::new(),
                server,
                _stop: stop,
            }
        }
        async fn restart(&mut self) {
            self.server.abort();
            db::recover_services(&self.root).await.unwrap();
            let (url, server, stop) = Self::serve(&self.root, self.driver.clone(), &self.id).await;
            self.url = url;
            self.server = server;
            self._stop = stop;
        }
        fn queue(&self, code: &str) {
            self.driver.scripts.lock().unwrap().push_back(code.into());
        }
        async fn conn_for_startup(&self) -> SqliteConnection {
            db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::ServiceStartup)
                .await
                .unwrap()
        }
        async fn conn(&self) -> SqliteConnection {
            db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Observation)
                .await
                .unwrap()
        }
        async fn post(&self, v: Value, expected: StatusCode) -> Value {
            let r = self
                .client
                .post(&self.url)
                .header("content-type", "application/json")
                .body(v.to_string())
                .send()
                .await
                .unwrap();
            let status = r.status();
            let text = r.text().await.unwrap();
            assert_eq!(status, expected, "{text}");
            serde_json::from_str(&text).unwrap()
        }
        async fn status(&self) -> Value {
            let r = self.client.get(&self.url).send().await.unwrap();
            let r = r.error_for_status().unwrap().text().await.unwrap();
            serde_json::from_str(&r).unwrap()
        }
        async fn wait(&self, expected: &str) -> Value {
            tokio::time::timeout(Duration::from_secs(70), async {
                loop {
                    let out = self.status().await;
                    let state = &out["session"]["state"];
                    if state != "running" {
                        assert_eq!(state, expected, "{out}");
                        return out;
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await
            .unwrap()
        }
        async fn start(&self, code: &str, state: &str) -> Value {
            self.queue(code);
            self.post(json!({"action": "prepare" }), StatusCode::ACCEPTED)
                .await;
            self.wait(state).await
        }
        fn draft(&self, s: &Value) -> PathBuf {
            self.root
                .join("onboarding-worktrees")
                .join(s["mission_id"].as_str().unwrap())
        }
    }
    impl Drop for App {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboarding_does_not_accept_a_kickoff_reply_without_repository_research() {
        let app = App::new().await;
        let status = app
            .start("return 'A generic project summary.'", "failed")
            .await;
        assert!(
            status["session"]["notice"]
                .as_str()
                .unwrap()
                .contains("without inspecting the project")
        );
        assert_eq!(status["session"]["history"][0]["assistant"], "");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stopping_an_onboarding_turn_clears_its_approval_and_allows_follow_up() {
        let app = App::new().await;
        app.queue("await read({path:'AGENTS.md'}); return 'Research complete.'");
        app.post(
            json!({"action":"prepare","permission_mode":"ask_for_approval"}),
            StatusCode::ACCEPTED,
        )
        .await;
        app.wait("discussing").await;
        app.queue("return text(await bash({command:'git status --short'}));");
        app.post(
            json!({"action":"message","text":"Check Git."}),
            StatusCode::ACCEPTED,
        )
        .await;
        let running = app.status().await;
        let attempt = running["session"]["attempt"].as_str().unwrap();
        let pending = async || {
            db::codemode::active_pending_approval_for_turn_sqlx(
                &mut app.conn().await,
                db::activity::Scope::Onboarding,
                attempt,
            )
            .await
            .unwrap()
        };
        tokio::time::timeout(Duration::from_secs(15), async {
            while pending().await.is_none() {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the running turn must request approval");
        app.post(
            json!({"action":"set_permission_mode","attempt":attempt,"permission_mode":"full_access"}),
            StatusCode::OK,
        )
        .await;
        assert!(
            pending().await.is_some(),
            "a picker change must not approve the command"
        );
        assert_eq!(
            app.status().await["session"]["permission_mode"],
            "full_access"
        );
        app.post(json!({"action":"stop","attempt":attempt}), StatusCode::OK)
            .await;
        assert!(pending().await.is_none());
        assert!(app.draft(&running).is_dir());
        app.queue("await write({path:'AGENTS.md',content:'Saved after Stop'}); return 'Continuing the discussion.';");
        app.post(
            json!({"action":"message","text":"Continue."}),
            StatusCode::ACCEPTED,
        )
        .await;
        app.wait("discussing").await;
        assert_eq!(
            fs::read_to_string(app.draft(&running).join("AGENTS.md")).unwrap(),
            "Saved after Stop",
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboarding_mode_change_preserves_the_existing_decision_and_applies_to_the_next_tool() {
        let app = App::new().await;
        app.queue("await read({path:'AGENTS.md'}); return 'Research complete.'");
        app.post(
            json!({"action":"prepare","permission_mode":"ask_for_approval"}),
            StatusCode::ACCEPTED,
        )
        .await;
        app.wait("discussing").await;
        app.queue(
            "try { await write({path:'denied.txt',content:'no'}); } catch {}
             await write({path:'allowed.txt',content:'yes'}); return 'Done.'",
        );
        app.post(
            json!({"action":"message","text":"Write both files."}),
            StatusCode::ACCEPTED,
        )
        .await;
        let running = app.status().await;
        let attempt = running["session"]["attempt"].as_str().unwrap();
        let card = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Some(card) = db::codemode::active_pending_approval_for_turn_sqlx(
                    &mut app.conn().await,
                    db::activity::Scope::Onboarding,
                    attempt,
                )
                .await
                .unwrap()
                {
                    break card;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the first write must request approval");
        app.post(
            json!({"action":"set_permission_mode","attempt":attempt,"permission_mode":"accept_edits"}),
            StatusCode::OK,
        )
        .await;
        let host = app.url.split("/v1/").next().unwrap();
        let response = app
            .client
            .post(format!(
                "{host}{}/{}",
                sakti_protocol::CODEMODE_APPROVALS_PATH,
                card.approval_id
            ))
            .header("content-type", "application/json")
            .body(r#"{"decision":"deny"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        app.wait("discussing").await;
        let draft = app.draft(&running);
        assert!(!draft.join("denied.txt").exists());
        assert_eq!(
            fs::read_to_string(draft.join("allowed.txt")).unwrap(),
            "yes"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_interrupted_turn_accepts_a_new_message_after_restart() {
        let mut app = App::new().await;
        let failed = app.start(
            "await write({path:'AGENTS.md',content:'Keep this draft'}); throw Error('Provider stopped');",
            "failed",
        ).await;
        let draft = app.draft(&failed);
        assert_eq!(
            fs::read_to_string(draft.join("AGENTS.md")).unwrap(),
            "Keep this draft"
        );
        // Reproduce a Host exit before the dispatched turn's final save.
        sqlx::query(
            "UPDATE project_onboarding SET document=json_set(document,'$.state','running',
             '$.uncertain_dispatch',json('false'))
             WHERE project_id=?",
        )
        .bind(&app.id)
        .execute(&mut app.conn_for_startup().await)
        .await
        .unwrap();
        app.restart().await;
        assert_eq!(app.status().await["session"]["state"], "failed");
        let recovery_url =
            app.url.split("/v1/").next().unwrap().to_owned() + "/v1/workspace/recovery";
        let recovery: Value = serde_json::from_str(
            &app.client
                .get(recovery_url)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(recovery["items"][0]["state"], "blocked");
        assert_eq!(app.driver.prompts.lock().unwrap().len(), 1);

        let set_script_status = async |status: &str| {
            sqlx::query("UPDATE codemode_runs SET status=? WHERE scope='onboarding' AND turn_id=?")
                .bind(status)
                .bind(failed["session"]["attempt"].as_str().unwrap())
                .execute(&mut app.conn_for_startup().await)
                .await
                .unwrap()
                .rows_affected()
        };
        assert_eq!(set_script_status("running").await, 1);
        let message = json!({"action":"message","text":"Continue with the existing draft."});
        app.post(message.clone(), StatusCode::CONFLICT).await;
        assert_eq!(set_script_status("failed").await, 1);

        app.queue("return 'Continuing with the saved draft.'");
        app.post(message, StatusCode::ACCEPTED).await;
        let next = app.wait("discussing").await;
        assert_ne!(next["session"]["attempt"], failed["session"]["attempt"]);
        assert_eq!(
            next["session"]["history"][0],
            failed["session"]["history"][0]
        );
        assert_eq!(
            next["session"]["history"][1]["user"],
            "Continue with the existing draft."
        );
        assert_eq!(app.driver.prompts.lock().unwrap().len(), 2);
        assert_eq!(
            fs::read_to_string(draft.join("AGENTS.md")).unwrap(),
            "Keep this draft"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn recovery_rejects_invalid_envelopes_and_reconciles_legacy_and_stopped_rows() {
        const GET: &str = "/v1/workspace/recovery";
        const POST: &str = "/v1/workspace/recovery/resume-all";
        let mut app = App::new().await;
        let legacy = app.start("return 'No research.'", "failed").await;
        let origin = |app: &App| app.url.split("/v1/").next().unwrap().to_owned();
        let get = |app: &App| app.client.get(format!("{}{GET}", origin(app)));
        // A semantic refusal is not a provider outage.
        let response = get(&app).send().await.unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(
            serde_json::from_str::<Value>(&response.text().await.unwrap()).unwrap()["items"],
            json!([])
        );
        let target = json!({"scope":"onboarding","mission_id":legacy["mission_id"],"attempt_id":legacy["session"]["attempt"]});
        let id = Uuid::new_v4().to_string();
        for body in [
            json!({"request_id":id,"items":[]}),
            json!({"request_id":id,"items":[target,target]}),
            json!({"request_id":"00000000-0000-0000-0000-000000000000","items":[target]}),
            json!({"request_id":id,"items":[target],"prompt":"do not accept"}),
            json!({"request_id":id,"items":[{"scope":"worker","mission_id":target["mission_id"],"attempt_id":target["attempt_id"]}]}),
        ] {
            let r = app
                .client
                .post(format!("{}{POST}", origin(&app)))
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::BAD_REQUEST);
            assert_eq!(r.headers()["cache-control"], "no-store");
            assert!(
                serde_json::from_str::<Value>(&r.text().await.unwrap()).unwrap()["message"]
                    .is_string()
            );
        }
        let prompts = app.driver.prompts.lock().unwrap().len();
        // Simulate a legacy disk image with an unacknowledged, partial turn:
        // startup is allowed to classify, never to invoke it.
        sqlx::query(
            "UPDATE project_onboarding SET document=json_set(json_remove(document,'$.recovery'),
             '$.state','running','$.history[#-1].assistant','partial') WHERE project_id=?",
        )
        .bind(&app.id)
        .execute(&mut app.conn_for_startup().await)
        .await
        .unwrap();
        app.restart().await;
        let r = get(&app).send().await.unwrap();
        let rows: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
        assert_eq!(rows["items"][0]["state"], "blocked");
        assert_eq!(
            app.status().await["session"]["history"][0]["assistant"],
            "partial"
        );
        // Durable claim committed, then Host lost before dispatch/response.
        // Replaying that exact receipt must not launch; the abandoned successor
        // remains blocked, never inferred to have been undispatched.
        let next = Uuid::new_v4().to_string();
        let req = json!({"request_id":id,"items":[target]});
        {
            let mut c = app.conn_for_startup().await;
            let canonical = format!(
                r#"[{{"scope":"onboarding","mission_id":{},"attempt_id":{}}}]"#,
                target["mission_id"], target["attempt_id"]
            );
            sqlx::query("INSERT INTO workspace_recovery_requests VALUES (?,?)")
                .bind(&id)
                .bind(&canonical)
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query("INSERT INTO workspace_recovery_results VALUES (?,?,?,'resumed',NULL)")
                .bind(&id)
                .bind(target["mission_id"].as_str().unwrap())
                .bind(target["attempt_id"].as_str().unwrap())
                .execute(&mut c)
                .await
                .unwrap();
            sqlx::query(
                "UPDATE project_onboarding SET document=json_set(document,'$.attempt',?,'$.state','running') WHERE project_id=?",
            )
            .bind(&next)
            .bind(&app.id)
            .execute(&mut c)
            .await
            .unwrap();
        }
        app.restart().await;
        let r = app
            .client
            .post(format!("{}{POST}", origin(&app)))
            .header("content-type", "application/json")
            .body(req.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let receipt: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
        assert_eq!(receipt["results"][0]["outcome"], "resumed");
        let r = get(&app).send().await.unwrap();
        let rows: Value = serde_json::from_str(&r.text().await.unwrap()).unwrap();
        assert_eq!(rows["items"][0]["attempt_id"], next);
        assert_eq!(rows["items"][0]["state"], "blocked");
        // Lost human cancel waiter: the durable stop fence survives restart.
        sqlx::query(
            "UPDATE project_onboarding SET document=json_set(document,'$.state','running',
             '$.stop_requested',json('true')) WHERE project_id=?",
        )
        .bind(&app.id)
        .execute(&mut app.conn_for_startup().await)
        .await
        .unwrap();
        app.restart().await;
        let r = get(&app).send().await.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&r.text().await.unwrap()).unwrap()["items"],
            json!([])
        );
        assert_eq!(app.driver.prompts.lock().unwrap().len(), prompts);
        app.queue("return 'Continuing with the existing draft.'");
        app.post(
            json!({"action":"message","text":"Continue from the saved draft."}),
            StatusCode::ACCEPTED,
        )
        .await;
        let continued = app.wait("discussing").await;
        assert_ne!(continued["session"]["attempt"], next);
        assert_eq!(continued["session"]["history"][0]["assistant"], "partial");
        assert_eq!(
            continued["session"]["history"][1]["user"],
            "Continue from the saved draft."
        );
        assert_eq!(app.driver.prompts.lock().unwrap().len(), prompts + 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn permission_mode_is_inherited_and_changes_survive_restart() {
        let mut app = App::new().await;
        app.queue("await read({path:'AGENTS.md'}); return 'Review the setup together.'");
        app.post(
            json!({"action":"prepare","permission_mode":"full_access"}),
            StatusCode::ACCEPTED,
        )
        .await;
        let status = app.wait("discussing").await;
        assert_eq!(status["session"]["permission_mode"], "full_access");
        // Reopening an existing mission must not replace its saved permission.
        app.post(
            json!({"action":"prepare","permission_mode":"ask_for_approval"}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            app.status().await["session"]["permission_mode"],
            "full_access"
        );
        app.post(
            json!({
                "action":"set_permission_mode",
                "attempt":status["session"]["attempt"],
                "permission_mode":"ask_for_approval",
            }),
            StatusCode::OK,
        )
        .await;
        app.restart().await;
        assert_eq!(
            app.status().await["session"]["permission_mode"],
            "ask_for_approval"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_dirty_confirmation_and_repin() {
        let a = App::new().await;
        let base = git(&a.repo, &["rev-parse", "HEAD"]);
        fs::write(a.repo.join("user-notes"), "keep me").unwrap();
        assert!(
            a.status().await["changes"]["entries"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let s = a.start("const p=await onboarding.commit_existing_changes({message:'Save my draft notes'}); if(!p.pending_confirmation) throw Error(JSON.stringify(p)); return p.message;", "discussing").await;
        let tree = a.draft(&s);
        assert_eq!(git(&tree, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
        assert_eq!(git(&tree, &["rev-parse", "HEAD"]), base);
        assert!(!tree.join("user-notes").exists());
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), base);
        assert!(!a.driver.prompts.lock().unwrap()[0].contains("user-notes"));
        let confirm = json!({"action": "confirm", "proposal_id": s["session"]["proposal"]["id"] });
        a.post(
            json!({"action": "confirm", "proposal_id": "wrong" }),
            StatusCode::CONFLICT,
        )
        .await;
        fs::write(a.repo.join("user-notes"), "not approved").unwrap();
        a.post(confirm.clone(), StatusCode::CONFLICT).await;
        fs::write(a.repo.join("user-notes"), "keep me").unwrap();
        a.post(confirm, StatusCode::OK).await;
        assert_eq!(
            git(&a.repo, &["log", "-1", "--format=%s"]),
            "Save my draft notes"
        );
        assert_eq!(
            git(&tree, &["rev-parse", "HEAD"]),
            git(&a.repo, &["rev-parse", "HEAD"])
        );
        assert_eq!(
            fs::read_to_string(tree.join("user-notes")).unwrap(),
            "keep me"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn main_status_is_live_bounded_and_cannot_authorize_or_research_the_draft() {
        let a = App::new().await;
        let base = git(&a.repo, &["rev-parse", "HEAD"]);
        let prefix = "a".repeat(130);
        fs::create_dir(a.repo.join(&prefix)).unwrap();
        fs::write(
            a.repo.join(prefix).join("b".repeat(120)),
            "main-only contents",
        )
        .unwrap();
        for i in 0..32 {
            fs::write(a.repo.join(format!("z-only-{i:02}")), "main-only contents").unwrap();
        }
        let before = git(&a.repo, &["status", "--porcelain=v1", "-uall"]);
        let s = a.start(r#"
const m = await onboarding.main_status({});
if (Object.keys(m).sort().join(",") !== "branch,dirty_count,dirty_entries,main_head,truncated" ||
    m.branch !== "refs/heads/main" || !m.main_head || m.dirty_count !== 33 ||
    m.dirty_entries.length !== 32 || !m.truncated ||
    !m.dirty_entries.every(e => e.startsWith("?? ") && [...e].length <= 240) ||
    !m.dirty_entries.some(e => [...e].length === 240) ||
    !m.dirty_entries.includes("?? z-only-00") ||
    JSON.stringify(m).includes("main-only contents")) throw Error("Incorrect main status");
const bad = await onboarding.main_status({path:"../another-project"});
if (bad.code !== "precondition_failed") throw Error("Unexpected argument accepted");
const ready = await onboarding.ready({summary:"Keep",captain_handoff:"No changes",workflow_skills:[[],[],[],[]],allow_no_changes:true});
if (ready.code !== "precondition_failed" || !ready.reason.includes("Inspect")) throw Error("Read authorized ready");
await read({path:"AGENTS.md"});
return "Main checkout inspected only";
"#, "discussing").await;
        assert!(s["session"].get("proposal").is_none());
        assert!(s["session"].get("changes").is_none());
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), base);
        assert_eq!(git(&a.repo, &["status", "--porcelain=v1", "-uall"]), before);
        assert!(git(&a.repo, &["diff", "--cached", "--name-only"]).is_empty());
        let draft = a.draft(&s);
        assert_eq!(git(&draft, &["rev-parse", "HEAD"]), base);
        assert!(git(&draft, &["status", "--porcelain=v1", "-uall"]).is_empty());
        assert!(!draft.join("z-only-00").exists());
        let prompts = a.driver.prompts.lock().unwrap();
        let ctx: Value = serde_json::from_str(prompts[0].lines().last().unwrap()).unwrap();
        assert_eq!(ctx["main_checkout"]["dirty_count"], 33);
        assert_eq!(ctx["main_checkout"]["main_head"], base);
        assert_eq!(ctx["main_checkout"].as_object().unwrap().len(), 4);
        assert_eq!(ctx.as_object().unwrap().len(), 5);
        assert!(!ctx.to_string().contains("z-only"));
    }

    const DRAFT: &str = r#"
const ready={summary:"Configure scripts and docs",captain_handoff:"Use the check task locally.",workflow_skills:[[],[],["tdd"],[]]};
const err=async(x,term)=>{const r=await onboarding.ready(x);if(r.code!=="precondition_failed"||!r.reason.includes(term))throw Error(JSON.stringify(r));};
await err(ready,"Inspect");
const large=await read({path:"big.txt",limit:5000});if(large.content.length<=32768)throw Error("short page");
await write({path:"docs/guide.md",content:"Local guide\n"});
await err(ready,".agents/sakti.json is required");
await err({...ready,allow_no_changes:true},".agents/sakti.json is required");
await write({path:".agents/sakti.json",content:"{"});await err(ready,"sakti.json");
await write({path:".agents/sakti.json",content:JSON.stringify({scripts:[{name:"check",command:"make check",mode:"task",cwd:"."}]})});
await err({...ready,workflow_skills:[["unknown"],[],[],[]]},"enabled");
await err({...ready,captain_handoff:"é".repeat(8193)},"16384");
const result=await onboarding.ready(ready);if(result.ready!==true)throw Error(JSON.stringify(result));
await err(ready,"already");return "Reviewed";
"#;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn git_shows_live_onboarding_changes_from_the_draft_only() {
        let app = App::new().await;
        let origin = app.url.split("/v1/").next().unwrap();
        let reviewed = app.start(DRAFT, "ready").await;
        let draft = app.draft(&reviewed);
        fs::write(draft.join("AGENTS.md"), "Staged guidance\n").unwrap();
        git(&draft, &["add", "AGENTS.md"]);
        fs::write(draft.join("AGENTS.md"), "Working draft guidance\n").unwrap();
        fs::write(app.repo.join("main-only.txt"), "Leave this in main\n").unwrap();
        let mission = reviewed["mission_id"].as_str().unwrap();
        let url = format!("{origin}/v1/missions/{mission}/git");
        let snapshot = async || {
            let response = app.client.get(&url).send().await.unwrap();
            let status = response.status();
            let body = serde_json::from_str::<Value>(&response.text().await.unwrap()).unwrap();
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        };
        let current = snapshot().await;
        assert_eq!(current["mission_id"], mission);
        assert_eq!(current["workflow"], "onboarding");
        let project = &current["projects"][0];
        assert_eq!(project["project_id"], app.id);
        assert_eq!(project["status"], "ready");
        assert_eq!(project["workers"], json!([]));
        let changes = &project["changes"];
        assert_eq!(changes["staged"]["entries"][0]["path"], "AGENTS.md");
        assert!(
            changes["staged"]["entries"][0]["content"]["patch"]
                .as_str()
                .unwrap()
                .contains("+Staged guidance")
        );
        assert!(
            changes["unstaged"]["entries"][0]["content"]["patch"]
                .as_str()
                .unwrap()
                .contains("+Working draft guidance")
        );
        let paths = changes["untracked"]["entries"].as_array().unwrap();
        assert!(
            paths
                .iter()
                .any(|file| file["path"] == ".agents/sakti.json")
        );
        assert!(!paths.iter().any(|file| file["path"] == "main-only.txt"));
        assert_eq!(
            fs::read_to_string(app.repo.join("AGENTS.md")).unwrap(),
            "Initial\n"
        );

        app.post(
            json!({"action":"cancel","attempt":reviewed["session"]["attempt"]}),
            StatusCode::OK,
        )
        .await;
        let closed = snapshot().await;
        assert_eq!(closed["projects"][0]["status"], "not_ready");
        assert!(closed["projects"][0]["changes"].is_null());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn files_list_and_open_the_onboarding_draft_before_completion() {
        let app = App::new().await;
        fs::write(app.repo.join("main-only.txt"), "Original checkout").unwrap();
        let ready = app.start(DRAFT, "ready").await;
        let origin = app.url.split("/v1/").next().unwrap();
        let mission = ready["mission_id"].as_str().unwrap();
        let files = |project| format!("{origin}/v1/missions/{mission}/projects/{project}/files");
        let client = &app.client;
        let get = |url: String| async move {
            let response = client.get(url).send().await.unwrap();
            let status = response.status();
            let body = serde_json::from_str::<Value>(&response.text().await.unwrap()).unwrap();
            (status, body)
        };
        let url = files(&app.id);
        let (status, list) = get(url.clone()).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        let paths = list["paths"].as_array().unwrap();
        assert!(paths.contains(&json!("AGENTS.md")));
        assert!(paths.contains(&json!(".agents/sakti.json")));
        assert!(paths.contains(&json!("docs/guide.md")));
        assert!(!paths.contains(&json!("main-only.txt")));
        assert_eq!(
            get(format!("{url}?path=docs%2Fguide.md")).await,
            (StatusCode::OK, json!({"source":"Local guide\n"})),
        );
        assert_eq!(
            get(format!("{url}?path=%2E%2E%2Fmain-only.txt")).await.0,
            StatusCode::BAD_REQUEST,
        );
        assert_eq!(
            get(files(&Uuid::new_v4().to_string())).await,
            (
                StatusCode::NOT_FOUND,
                json!({"code":"project_not_in_mission"})
            ),
        );

        app.post(
            json!({"action":"complete","attempt":ready["session"]["attempt"]}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(
            get(url).await,
            (StatusCode::CONFLICT, json!({"code":"worktree_not_ready"}))
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboarding_ready_accepts_skills_beyond_the_recommendation_list() {
        let app = App::new().await;
        let mut c = app.conn_for_startup().await;
        for index in 0..25 {
            let name = format!("extra-{index:02}");
            let id = Uuid::new_v4().to_string();
            let path = app.root.join("skills").join(&id);
            fs::create_dir_all(&path).unwrap();
            fs::write(
                path.join("SKILL.md"),
                format!("---\nname: {name}\n---\nFixture."),
            )
            .unwrap();
            sqlx::query("INSERT INTO managed_skills VALUES (?1,'unit/fixture',?2,?2,1)")
                .bind(&id)
                .bind(&name)
                .execute(&mut c)
                .await
                .unwrap();
        }
        drop(c);
        let ready = app.start(r#"
const first = await skill.list({});
const later = await skill.list({offset:first.next_offset});
if (first.skills.some(s => s.name === "extra-24") || !later.skills.some(s => s.name === "extra-24"))
    throw Error("test skill must appear only on the later page");
await read({path:"AGENTS.md"});
await write({path:".agents/sakti.json",content:'{"scripts":[]}'});
const r = await onboarding.ready({summary:"Keep the agreed workflow",captain_handoff:"Read AGENTS.md.",workflow_skills:[[],["extra-24"],[],[]]});
if (r.ready !== true) throw Error(JSON.stringify(r));
return text(r);
"#, "ready").await;
        assert_eq!(ready["session"]["summary"], "Keep the agreed workflow");
        let complete = json!({"action":"complete","attempt":ready["session"]["attempt"]});
        let set_enabled = async |enabled: i64| {
            sqlx::query("UPDATE managed_skills SET enabled=? WHERE slug='extra-24'")
                .bind(enabled)
                .execute(&mut app.conn_for_startup().await)
                .await
                .unwrap()
                .rows_affected()
        };
        assert_eq!(set_enabled(0).await, 1);
        app.post(complete.clone(), StatusCode::CONFLICT).await;
        assert_eq!(set_enabled(1).await, 1);
        app.post(complete, StatusCode::OK).await;
        let row = db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(
            &mut app.conn().await,
        )
        .await
        .unwrap();
        assert_eq!(row[0].workflow_skills, vec![json!("extra-24")]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboarding_ready_distinguishes_rejection_validation_and_staging() {
        let app = App::new().await;
        let preflight = app.start(r#"
await read({path:"AGENTS.md"});
await write({path:".agents/sakti.json",content:'{"scripts":[]}'});
const draft = {summary:"Reviewed setup",captain_handoff:"Read AGENTS.md."};
const missing = await onboarding.ready(draft);
if (missing.ready !== false || missing.status !== "rejected" || !missing.reason.includes("workflow_skills"))
    throw Error(JSON.stringify(missing));
const mismatched = await onboarding.ready({...draft,workflow_skills:[[],["wrong-specify"],[],["wrong-verify"]]});
if (mismatched.ready !== false || mismatched.status !== "rejected" ||
    !mismatched.reason.includes("`wrong-specify` is unavailable for Specify") ||
    !mismatched.reason.includes("`wrong-verify` is unavailable for Verify"))
    throw Error(JSON.stringify(mismatched));
const checked = await onboarding.ready({...draft,workflow_skills:[[],[],["tdd"],[]],validate_only:true});
if (checked.ready !== false || checked.status !== "validated") throw Error(JSON.stringify(checked));
return text(mismatched, checked);
"#, "discussing").await;
        assert!(preflight["session"].get("changes").is_none());
        assert!(preflight["session"].get("summary").is_none());
        let response = preflight["session"]["history"][0]["assistant"]
            .as_str()
            .unwrap();
        assert!(
            response
                .contains("onboarding.ready · Review rejected\nThis call did not stage a review."),
            "{response}"
        );
        assert!(
            response.contains("onboarding.ready · Validation passed"),
            "{response}"
        );
        app.post(
            json!({"action":"complete","attempt":preflight["session"]["attempt"]}),
            StatusCode::CONFLICT,
        )
        .await;

        app.queue(r#"
await onboarding.ready({summary:"Review",captain_handoff:"Keep the draft.",workflow_skills:[[],[],[],["wrong-verify"]]});
return "The draft is ready.";
"#);
        app.post(
            json!({"action":"message","text":"Stage the setup with the chosen skills."}),
            StatusCode::ACCEPTED,
        )
        .await;
        let rejected = app.wait("discussing").await;
        assert!(rejected["session"].get("changes").is_none());
        assert!(
            rejected["session"]["notice"]
                .as_str()
                .is_some_and(|notice| notice.starts_with("Onboarding review rejected.")
                    && notice.contains("`wrong-verify`"))
        );

        app.queue(r#"
const draft = {summary:"Reviewed setup",captain_handoff:"Read AGENTS.md.",workflow_skills:[[],[],["tdd"],[]]};
const staged = await onboarding.ready(draft);
if (staged.ready !== true || staged.status !== "staged") throw Error(JSON.stringify(staged));
const repeat = await onboarding.ready({...draft, summary:"Must not replace the first review"});
if (repeat.ready !== false || repeat.status !== "already_staged") throw Error(JSON.stringify(repeat));
return text(staged, repeat);
"#);
        app.post(
            json!({"action":"message","text":"Stage the reviewed setup."}),
            StatusCode::ACCEPTED,
        )
        .await;
        let staged = app.wait("ready").await;
        assert_eq!(staged["session"]["summary"], "Reviewed setup");
        assert!(staged["session"]["changes"].is_object());
        assert!(staged["session"]["notice"].is_null());
        let response = staged["session"]["history"][2]["assistant"]
            .as_str()
            .unwrap();
        assert!(
            response.contains("onboarding.ready · Review staged"),
            "{response}"
        );
        assert!(
            response.contains("onboarding.ready · Review already staged"),
            "{response}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn changing_harness_keeps_staged_proposal_permission_and_exact_draft() {
        let app = App::new().await;
        fs::write(app.repo.join("local-only.txt"), "not approved").unwrap();
        let initial = app.start(
            "await read({path:'AGENTS.md'}); return await onboarding.commit_existing_changes({message:'Keep draft'});",
            "discussing",
        ).await;
        let proposal = initial["session"]["proposal"]["id"].as_str().unwrap();
        let base = git(&app.repo, &["rev-parse", "HEAD"]);
        app.queue(r#"
const r = await onboarding.ready({summary:"Try validation",captain_handoff:"Keep draft",workflow_skills:[[],[],[],[]],validate_only:true});
if (r.status !== "rejected" || !r.reason.includes("pending main-checkout commit proposal"))
    throw Error(JSON.stringify(r));
return "Discuss only";
"#);
        app.post(
            json!({"action":"message","text":"Discuss without approving","selection":{
                "configuration":{"agent_id":"mistral-vibe","model":"fixture-B","options":{}},
                "profile_id":null
            }}),
            StatusCode::ACCEPTED,
        )
        .await;
        let changed = app.wait("discussing").await;
        assert_eq!(initial["mission_id"], changed["mission_id"]);
        assert_eq!(changed["session"]["proposal"]["id"], proposal);
        assert_eq!(
            changed["session"]["permission_mode"],
            initial["session"]["permission_mode"]
        );
        assert_eq!(git(&app.repo, &["rev-parse", "HEAD"]), base);
        assert!(!app.draft(&changed).join("local-only.txt").exists());
        app.post(
            json!({"action":"reject","proposal_id":proposal}),
            StatusCode::OK,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_structured_same_script_retry_and_full_file_edits() {
        let a = App::new().await;
        let s = a.start(DRAFT, "ready").await;
        let files = &s["session"]["changes"]["untracked"]["entries"];
        assert!(
            files
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["path"] == "docs/guide.md")
        );
        assert!(
            files
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["path"] == ".agents/sakti.json")
        );
        assert!(!a.repo.join("docs/guide.md").exists());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_follow_up_and_restart_keep_exact_draft() {
        let mut a = App::new().await;
        let s = a.start(DRAFT, "ready").await;
        let path = a.draft(&s);
        a.queue("await edit({path:'AGENTS.md',old_text:'Initial',new_text:'Updated'}); const r=await onboarding.ready({summary:'Update guidance',captain_handoff:'Read AGENTS.md',workflow_skills:[[],[],[],[]]}); if(!r.ready)throw Error(JSON.stringify(r)); return 'Updated';");
        a.post(
            json!({"action": "message", "text": "Update AGENTS.md too" }),
            StatusCode::ACCEPTED,
        )
        .await;
        let before = a.wait("ready").await;
        assert_ne!(s["session"]["attempt"], before["session"]["attempt"]);
        a.restart().await;
        let after = a.status().await;
        assert_eq!(after, before);
        assert_eq!(a.draft(&after), path);
        assert_eq!(
            fs::read_to_string(path.join("AGENTS.md")).unwrap(),
            "Updated\n"
        );
        assert_eq!(
            fs::read_to_string(a.repo.join("AGENTS.md")).unwrap(),
            "Initial\n"
        );
        assert_eq!(after["session"]["history"].as_array().unwrap().len(), 2);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_complete_integrates_prunes_and_notifies_once() {
        let mut a = App::new().await;
        fs::write(a.repo.join("unrelated"), "my draft").unwrap();
        let s = a.start(DRAFT, "ready").await;
        let path = a.draft(&s);
        let complete = json!({"action": "complete", "attempt": s["session"]["attempt"] });
        a.post(complete.clone(), StatusCode::OK).await;
        a.restart().await;
        a.post(complete, StatusCode::OK).await;
        assert!(!path.exists());
        assert!(
            !git(&a.repo, &["worktree", "list", "--porcelain"]).contains("onboarding-worktrees")
        );
        assert_eq!(a.status().await["session"]["state"], "done");
        assert_eq!(
            fs::read_to_string(a.repo.join("unrelated")).unwrap(),
            "my draft"
        );
        let all = db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(
            &mut a.conn().await,
        )
        .await
        .unwrap();
        assert_eq!(all.len(), 1);
        let n = &all[0];
        assert_eq!(n.project_id, a.id);
        assert_eq!(n.project_name, "Fixture");
        assert_eq!(n.root_path, a.repo.to_str().unwrap());
        assert_eq!(n.branch, "main");
        assert_eq!(n.commit_oid, git(&a.repo, &["rev-parse", "HEAD"]));
        assert_eq!(n.captain_handoff, "Use the check task locally.");
        assert_eq!(
            n.changed_files,
            vec![json!(".agents/sakti.json"), json!("docs/guide.md")]
        );
        assert_eq!(n.workflow_skills, vec![json!("tdd")]);
        assert_eq!(n.scripts[0]["command"], "make check");
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboard_complete_integrates_review_after_unrelated_main_commit() {
        let mut a = App::new().await;
        fs::write(a.repo.join("old-guide.md"), "Keep this guide\n").unwrap();
        git(&a.repo, &["add", "old-guide.md"]);
        git(&a.repo, &["commit", "-qm", "Add guide before onboarding"]);
        let started = a
            .start("await ls({}); return 'Project reviewed.';", "discussing")
            .await;
        let draft = a.draft(&started);
        fs::create_dir(draft.join("references")).unwrap();
        fs::rename(
            draft.join("old-guide.md"),
            draft.join("references/guide.md"),
        )
        .unwrap();
        a.queue(r#"
await write({path:"docs/guide.md",content:"Local guide\n"});
await write({path:".agents/sakti.json",content:'{"scripts":[]}'});
const result = await onboarding.ready({summary:"Review guides and setup",captain_handoff:"Read the guides",workflow_skills:[[],[],[],[]]});
if (!result.ready) throw Error(JSON.stringify(result));
return "Reviewed";
"#);
        a.post(
            json!({"action": "message", "text": "Review the setup and guide move."}),
            StatusCode::ACCEPTED,
        )
        .await;
        let s = a.wait("ready").await;
        let path = a.draft(&s);
        let complete = json!({"action": "complete", "attempt": s["session"]["attempt"]});
        fs::write(a.repo.join("independent"), "committed on main").unwrap();
        git(&a.repo, &["add", "independent"]);
        git(&a.repo, &["commit", "-qm", "Advance main separately"]);
        let advanced = git(&a.repo, &["rev-parse", "HEAD"]);
        fs::write(a.repo.join("independent"), "local edit on main").unwrap();
        fs::write(a.repo.join("AGENTS.md.other"), "staged on main").unwrap();
        git(&a.repo, &["add", "AGENTS.md.other"]);

        a.post(complete.clone(), StatusCode::OK).await;
        let head = git(&a.repo, &["rev-parse", "HEAD"]);
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD^"]), advanced);
        assert_eq!(
            git(
                &a.repo,
                &["diff", "--no-renames", "--name-status", &advanced, &head]
            ),
            "A\t.agents/sakti.json\nA\tdocs/guide.md\nD\told-guide.md\nA\treferences/guide.md"
        );
        assert_eq!(
            git(&a.repo, &["status", "--porcelain"]),
            "A  AGENTS.md.other\n M independent"
        );
        assert_eq!(
            fs::read_to_string(a.repo.join("docs/guide.md")).unwrap(),
            "Local guide\n"
        );
        assert_eq!(
            fs::read_to_string(a.repo.join("references/guide.md")).unwrap(),
            "Keep this guide\n"
        );
        assert!(!path.exists());
        a.restart().await;
        a.post(complete, StatusCode::OK).await;
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), head);
        let notifications = db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(
            &mut a.conn().await,
        )
        .await
        .unwrap();
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].commit_oid, head);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboard_complete_recovers_after_merge_before_saving_completion() {
        let mut a = App::new().await;
        let s = a.start(DRAFT, "ready").await;
        let complete = json!({"action": "complete", "attempt": s["session"]["attempt"]});
        fs::write(a.repo.join("unrelated"), "an unrelated commit").unwrap();
        git(&a.repo, &["add", "unrelated"]);
        git(&a.repo, &["commit", "-qm", "Advance main"]);
        let advanced = git(&a.repo, &["rev-parse", "HEAD"]);
        sqlx::raw_sql(
            "CREATE TRIGGER fixture_fail_completion BEFORE UPDATE ON project_onboarding
             WHEN json_extract(NEW.document,'$.state')='done'
             BEGIN SELECT RAISE(ABORT,'fixture completion write interrupted'); END;",
        )
        .execute(&mut a.conn_for_startup().await)
        .await
        .unwrap();
        a.post(complete.clone(), StatusCode::SERVICE_UNAVAILABLE)
            .await;
        let integrated = git(&a.repo, &["rev-parse", "HEAD"]);
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD^"]), advanced);
        assert_eq!(a.status().await["session"]["state"], "ready");
        assert!(a.draft(&s).exists());
        assert!(
            db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(
                &mut a.conn().await
            )
            .await
            .unwrap()
            .is_empty()
        );

        sqlx::raw_sql("DROP TRIGGER fixture_fail_completion")
            .execute(&mut a.conn_for_startup().await)
            .await
            .unwrap();
        fs::write(a.repo.join("after-integration"), "another unrelated commit").unwrap();
        git(&a.repo, &["add", "after-integration"]);
        git(&a.repo, &["commit", "-qm", "Advance after integration"]);
        let later = git(&a.repo, &["rev-parse", "HEAD"]);
        a.restart().await;
        a.post(complete, StatusCode::OK).await;
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), later);
        assert_eq!(a.status().await["session"]["state"], "done");
        assert!(!a.draft(&s).exists());
        let notifications = db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(
            &mut a.conn().await,
        )
        .await
        .unwrap();
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].commit_oid, integrated);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn onboard_complete_reports_path_obstructions_and_preserves_the_draft() {
        let a = App::new().await;
        let s = a.start(DRAFT, "ready").await;
        let complete = json!({"action": "complete", "attempt": s["session"]["attempt"]});
        let original = git(&a.repo, &["rev-parse", "HEAD"]);
        fs::write(a.repo.join(".gitignore"), "/docs\n").unwrap();
        fs::write(a.repo.join("docs"), "local path obstruction").unwrap();
        let blocked = a.post(complete.clone(), StatusCode::CONFLICT).await;
        let message = blocked["message"].as_str().unwrap();
        assert!(
            message.contains("Local files") && message.contains("\"docs\""),
            "{message}"
        );
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), original);
        git(&a.repo, &["add", "--force", "docs"]);
        git(
            &a.repo,
            &[
                "commit",
                "-qm",
                "Add a file where onboarding adds a directory",
            ],
        );
        let advanced = git(&a.repo, &["rev-parse", "HEAD"]);
        let blocked = a.post(complete, StatusCode::CONFLICT).await;
        let message = blocked["message"].as_str().unwrap();
        assert!(
            message.contains("changed the reviewed paths") && message.contains("\"docs\""),
            "{message}"
        );
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), advanced);
        assert_eq!(
            fs::read_to_string(a.repo.join("docs")).unwrap(),
            "local path obstruction"
        );
        assert_eq!(
            fs::read_to_string(a.draft(&s).join("docs/guide.md")).unwrap(),
            "Local guide\n"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_main_drift_and_collisions_preserve_user_and_draft() {
        let a = App::new().await;
        let s = a.start(DRAFT, "ready").await;
        let path = a.draft(&s);
        let complete = json!({"action": "complete", "attempt": s["session"]["attempt"] });
        let original = git(&a.repo, &["rev-parse", "HEAD"]);
        fs::create_dir(a.repo.join("docs")).unwrap();
        fs::write(a.repo.join("docs/guide.md"), "my version").unwrap();
        let blocked = a.post(complete.clone(), StatusCode::CONFLICT).await;
        assert!(
            blocked["message"]
                .as_str()
                .unwrap()
                .contains("docs/guide.md")
        );
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), original);
        git(&a.repo, &["add", "docs/guide.md"]);
        git(&a.repo, &["commit", "-qm", "independent"]);
        let moved = git(&a.repo, &["rev-parse", "HEAD"]);
        let blocked = a.post(complete, StatusCode::CONFLICT).await;
        assert!(
            blocked["message"]
                .as_str()
                .unwrap()
                .contains("docs/guide.md")
        );
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), moved);
        assert_eq!(
            fs::read_to_string(a.repo.join("docs/guide.md")).unwrap(),
            "my version"
        );
        assert_eq!(
            fs::read_to_string(path.join("docs/guide.md")).unwrap(),
            "Local guide\n"
        );
        assert!(
            db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(
                &mut a.conn().await
            )
            .await
            .unwrap()
            .is_empty()
        );
        a.post(
            json!({"action": "cancel", "attempt": s["session"]["attempt"] }),
            StatusCode::OK,
        )
        .await;
        assert!(!path.exists());
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), moved);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_requires_agents_in_reviewed_tree() {
        let a = App::new().await;
        git(&a.repo, &["rm", "AGENTS.md"]);
        git(&a.repo, &["commit", "-qm", "Remove fixture instructions"]);
        a.start(
            r#"
await ls({});
await write({path:".agents/sakti.json",content:'{"scripts":[]}'});
const request={summary:"Set up guidance",captain_handoff:"Read AGENTS.md",workflow_skills:[[],[],[],[]]};
const rejected=await onboarding.ready(request);
if(rejected.code!=="precondition_failed"||!rejected.reason.includes("AGENTS.md is required"))throw Error(JSON.stringify(rejected));
await write({path:"AGENTS.md",content:'# Project guidance\nRun the project checks before changing behavior.\n'});
const accepted=await onboarding.ready(request);
if(!accepted.ready)throw Error(JSON.stringify(accepted));
return "Ready for review";
"#,
            "ready",
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wave3_onboarding_unchanged_keeps_head_and_requires_opt_in() {
        let a = App::new().await;
        fs::create_dir(a.repo.join(".agents")).unwrap();
        fs::write(a.repo.join(".agents/sakti.json"), r#"{"scripts":[]}"#).unwrap();
        git(&a.repo, &["add", ".agents/sakti.json"]);
        git(&a.repo, &["commit", "-qm", "Keep empty script setup"]);
        let head = git(&a.repo, &["rev-parse", "HEAD"]);
        let s = a.start("await ls({}); const x={summary:'Existing setup',captain_handoff:'Use existing settings',workflow_skills:[[],[],[],[]]}; const r=await onboarding.ready(x); if(r.code!=='precondition_failed')throw Error('empty diff accepted');const ok=await onboarding.ready({...x,allow_no_changes:true});if(!ok.ready)throw Error(JSON.stringify(ok));", "ready").await;
        a.post(
            json!({"action": "complete", "attempt": s["session"]["attempt"] }),
            StatusCode::OK,
        )
        .await;
        assert_eq!(git(&a.repo, &["rev-parse", "HEAD"]), head);
    }
}
