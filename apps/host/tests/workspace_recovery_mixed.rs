//! Production registry/HTTP smoke plus a controlled role seam for commit-before-response loss.
//! No user account, real provider or repository is used.
#![allow(
    dead_code,
    unused_imports,
    reason = "Use the same path-mounted Host as onboarding_codemode"
)]
include!("../src/main.rs");
mod support;

mod cases {
    use crate::{
        agents, db, harnesses,
        onboarding::{
            self,
            recovery::{ListHook, ResumeHook, RoleRecovery, Target, callbacks},
        },
        support::Case,
    };
    use reqwest::Client;
    use reylo::sqlx::{self, Connection as _, SqliteConnection};
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};
    use tokio::{net::TcpListener, sync::watch, task::JoinHandle};

    const LIST: &str = "/v1/workspace/recovery";
    const POST: &str = "/v1/workspace/recovery/resume-all";
    fn id(n: usize) -> String {
        format!("00000000-0000-4000-8000-{n:012}")
    }
    fn t(scope: &str, n: usize) -> Value {
        json!({"scope":scope,"mission_id":id(n),"attempt_id":id(n+100)})
    }

    #[tokio::test]
    async fn production_registers_every_owner_and_replays_seven_obsolete_targets() {
        let case = Case::new();
        let host = case.start().await;
        assert_eq!(host.get(LIST).await, json!({"items":[]}));
        let mut items: Vec<_> = [
            "onboarding",
            "captain",
            "leader",
            "worker",
            "verify",
            "subagent",
            "assessment",
        ]
        .iter()
        .enumerate()
        .map(|(i, s)| t(s, i + 1))
        .collect();
        items.reverse();
        let req = json!({"request_id":id(500),"items":items});
        let receipt = host.post(POST, &req, 200).await;
        let rows = receipt["results"].as_array().unwrap();
        assert_eq!(rows.len(), 7);
        for (row, target) in rows.iter().zip(items.iter().rev()) {
            for k in ["scope", "mission_id", "attempt_id"] {
                assert_eq!(row[k], target[k]);
            }
            assert_eq!(row["outcome"], "stale");
            assert!(row["reason"].as_str().is_some_and(|s| !s.trim().is_empty()));
        }
        assert!(case.prompts().is_empty());
        host.stop().await;
        let host = case.start().await;
        assert_eq!(host.post(POST, &req, 200).await, receipt);
        assert!(case.prompts().is_empty());
        host.stop().await;
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        LoseFirst,
        WrongRole,
        Duplicate,
        BadReceipt,
    }
    #[derive(Clone)]
    struct Owner {
        root: PathBuf,
        fault: Fault,
        role: &'static str,
    }
    impl Owner {
        fn hooks(root: &Path, role: &'static str, fault: Fault) -> (ListHook, ResumeHook) {
            let owner = Self {
                root: root.into(),
                fault,
                role,
            };
            callbacks(
                &owner,
                |o| async move { o.list().await },
                |o, id, target| async move { o.claim(id, target).await },
            )
        }
        async fn list(&self) -> Result<Vec<Value>, String> {
            let mut db =
                db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Observation)
                    .await
                    .unwrap();
            let rows = sqlx::query_as::<_, (String, String)>(
                "SELECT target,attempt FROM fixture_targets WHERE role=? AND state='offered' ORDER BY target",
            ).bind(self.role).fetch_all(&mut db).await.unwrap();
            let mut out: Vec<_> = rows
                .into_iter()
                .map(|(target, attempt)| {
                    json!({
                        "scope":self.role, "mission_id":target, "attempt_id":attempt,
                        "title":"Example Mission", "state":"resumable", "reason":null
                    })
                })
                .collect();
            if self.role == "verify" && !out.is_empty() {
                if self.fault == Fault::WrongRole {
                    out[0]["scope"] = json!("worker");
                }
                if self.fault == Fault::Duplicate {
                    out[0]["mission_id"] = json!(id(1));
                }
            }
            Ok(out)
        }
        async fn claim(&self, id_req: String, t: Target) -> Result<Value, String> {
            assert_eq!(t.scope, self.role);
            let mut db = db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Delivery)
                .await
                .unwrap();
            let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
            // Exactly one synthetic parent, with a separate target and physical attempt for each child.
            let row: Option<String> = sqlx::query_scalar(
                "SELECT state FROM fixture_targets WHERE role=? AND target=? AND attempt=?",
            )
            .bind(self.role)
            .bind(&t.mission_id)
            .bind(&t.attempt_id)
            .fetch_optional(&mut *tx)
            .await
            .unwrap();
            let (outcome, reason) = match row.as_deref() {
                Some("offered") => {
                    let launched = sqlx::query(
                        "UPDATE fixture_targets SET state='launched',launches=launches+1
                         WHERE role=? AND target=? AND attempt=? AND state='offered'",
                    )
                    .bind(self.role)
                    .bind(&t.mission_id)
                    .bind(&t.attempt_id)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                    assert_eq!(launched.rows_affected(), 1);
                    ("resumed", None)
                }
                Some("blocked") => ("blocked", Some("The evidence changed.")),
                _ => ("stale", Some("The original attempt ended.")),
            };
            sqlx::query("INSERT INTO workspace_recovery_results VALUES (?,?,?,?,?)")
                .bind(id_req)
                .bind(&t.mission_id)
                .bind(&t.attempt_id)
                .bind(outcome)
                .bind(reason)
                .execute(&mut *tx)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            if self.fault == Fault::LoseFirst && self.role == "worker" {
                return Err("reply lost".into());
            }
            Ok(
                json!({"scope":if self.fault==Fault::BadReceipt {"leader"} else {self.role},
                "mission_id":t.mission_id, "attempt_id":t.attempt_id, "outcome":outcome, "reason":reason}),
            )
        }
    }

    struct App {
        base: String,
        host: JoinHandle<()>,
        _stop: watch::Sender<bool>,
        client: Client,
    }
    impl Drop for App {
        fn drop(&mut self) {
            self.host.abort();
        }
    }
    impl App {
        async fn open(root: &Path, fault: Fault) -> Self {
            let (captain_list, captain_resume) = Owner::hooks(root, "captain", fault);
            let (leader_list, leader_resume) = Owner::hooks(root, "leader", fault);
            let (worker_list, worker_resume) = Owner::hooks(root, "worker", fault);
            let (verify_list, verify_resume) = Owner::hooks(root, "verify", fault);
            let (subagent_list, subagent_resume) = Owner::hooks(root, "subagent", fault);
            let (assessment_list, assessment_resume) = Owner::hooks(root, "assessment", fault);
            let roles = RoleRecovery {
                captain_list,
                captain_resume,
                leader_list,
                leader_resume,
                worker_list,
                worker_resume,
                verify_list,
                verify_resume,
                subagent_list,
                subagent_resume,
                assessment_list,
                assessment_resume,
            };
            let (stop, rx) = watch::channel(false);
            let router = onboarding::router_with_recovery(
                root.into(),
                agents::open(root).await.unwrap(),
                harnesses::open(root).unwrap(),
                rx,
                roles,
            );
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", l.local_addr().unwrap());
            let host = tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
            Self {
                base,
                host,
                _stop: stop,
                client: Client::builder().no_proxy().build().unwrap(),
            }
        }
        async fn call(&self, request: Option<&Value>, code: u16) -> Value {
            let r = match request {
                None => self.client.get(self.base.clone() + LIST),
                Some(v) => self
                    .client
                    .post(self.base.clone() + POST)
                    .header("content-type", "application/json")
                    .body(v.to_string()),
            }
            .send()
            .await
            .unwrap();
            assert_eq!(r.status().as_u16(), code);
            assert_eq!(r.headers()["cache-control"], "no-store");
            serde_json::from_slice(&r.bytes().await.unwrap()).unwrap()
        }
    }

    async fn setup(root: &Path) -> SqliteConnection {
        let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::ServiceStartup)
            .await
            .unwrap();
        sqlx::raw_sql(concat!(
            "CREATE TABLE projects(project_id TEXT PRIMARY KEY,name TEXT);
             CREATE TABLE fixture_targets(parent TEXT NOT NULL,role TEXT NOT NULL,target TEXT PRIMARY KEY,
                attempt TEXT NOT NULL,state TEXT NOT NULL,launches INTEGER NOT NULL DEFAULT 0);",
            include_str!("fixtures/schema/agents.sql"),
            include_str!("fixtures/schema/project-onboarding.sql"),
            include_str!("fixtures/schema/workspace-recovery.sql"),
        )).execute(&mut db).await.unwrap();
        for (n, role) in [
            (1, "worker"),
            (2, "worker"),
            (3, "verify"),
            (4, "assessment"),
            (5, "subagent"),
        ] {
            sqlx::query("INSERT INTO fixture_targets(parent,role,target,attempt,state) VALUES (?,?,?,?,'offered')")
                .bind(id(999)).bind(role).bind(id(n)).bind(id(n+100)).execute(&mut db).await.unwrap();
        }
        db
    }

    async fn launched(db: &mut SqliteConnection) -> i64 {
        sqlx::query_scalar("SELECT coalesce(sum(launches),0) FROM fixture_targets")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn mixed_retry_after_commit_loss_never_claims_unclicked_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = setup(dir.path()).await;
        let app = App::open(dir.path(), Fault::LoseFirst).await;
        let list = app.call(None, 200).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 5);
        let req =
            json!({"request_id":id(90),"items":[t("assessment",4),t("verify",3),t("worker",1)]});
        sqlx::query("UPDATE fixture_targets SET state='blocked' WHERE target=?")
            .bind(id(3))
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("UPDATE fixture_targets SET attempt=? WHERE target=?")
            .bind(id(88))
            .bind(id(4))
            .execute(&mut db)
            .await
            .unwrap();
        assert_eq!(launched(&mut db).await, 0);
        app.call(Some(&req), 503).await;
        assert_eq!(launched(&mut db).await, 1);
        drop(app);
        let app = App::open(dir.path(), Fault::None).await;
        app.call(None, 200).await;
        let got = app.call(Some(&req), 200).await;
        assert_eq!(got["results"][0]["outcome"], "resumed");
        assert_eq!(got["results"][1]["outcome"], "blocked");
        assert_eq!(got["results"][2]["outcome"], "stale");
        assert_eq!(got["results"][2]["attempt_id"], id(104));
        assert_eq!(app.call(Some(&req), 200).await, got);
        let mut rebound = req.clone();
        rebound["items"][2]["scope"] = json!("verify");
        app.call(Some(&rebound), 409).await;
        assert_eq!(launched(&mut db).await, 1);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT launches FROM fixture_targets WHERE target=?")
                .bind(id(2))
                .fetch_one(&mut db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn invalid_registration_duplicate_namespace_and_unconfirmed_receipt_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = setup(dir.path()).await;
        for fault in [Fault::WrongRole, Fault::Duplicate] {
            let app = App::open(dir.path(), fault).await;
            assert!(app.call(None, 503).await.get("items").is_none());
        }
        let app = App::open(dir.path(), Fault::BadReceipt).await;
        for pair in [
            json!([t("worker", 1), t("verify", 1)]),
            json!([t("future", 1)]),
            json!([{"scope":"worker","attempt_id":id(2),"mission_id":"bad"}]),
        ] {
            app.call(Some(&json!({"request_id":id(81),"items":pair})), 400)
                .await;
        }
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workspace_recovery_requests")
                .fetch_one(&mut db)
                .await
                .unwrap(),
            0
        );
        let req = json!({"request_id":id(82),"items":[t("worker",1)]});
        app.call(Some(&req), 503).await;
        // The exact persisted evidence, not the malformed callback, resolves replay.
        assert_eq!(
            app.call(Some(&req), 200).await["results"][0]["scope"],
            "worker"
        );
    }
}
