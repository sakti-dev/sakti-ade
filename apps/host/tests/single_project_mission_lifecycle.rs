//! One live Host, one Project, real Worker commits and no seeded transitions.
#[allow(dead_code)]
mod support;

mod single_project_mission_lifecycle_fixtures;

use reqwest::Method;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use single_project_mission_lifecycle_fixtures::{Host, commit, head, repair_candidate};
use std::{fs, path::PathBuf};
use support::{Case, fixture, git, id};

const INITIAL: &str = "{\"items\": []}\n";
const FIXED: &str = "{\"items\": [], \"total\": 0}\n";
const TARGET: &str = "{\"items\":[],\"total\":0}\n";

#[tokio::test]
async fn findings_rebuild_then_conflict_and_separately_approved_repair() {
    let m = Mission::build().await;
    let first = m.worker(1, "items", &m.base, INITIAL).await;

    // Concurrent development on main, *after* the Build pin, while the
    // first Worker is blocked. Both Verify rounds must see this same tip.
    let target = commit(&m.repo, TARGET, "Publish compact response on main");
    assert_ne!(target, m.base);
    let before = m.target_log();
    assert_eq!(before, format!("{target}\n{}", m.base));
    m.finish(&first, &m.base).await;
    let failed = m.review(1, &first.commit, &target).await;
    m.host.case.release("verify-1");

    // Hold the supplemental Leader so the failed verdict cannot disappear
    // behind a fast second Build. No manual Verify or rework endpoint.
    let leader = m.gate("rework", "verify").await;
    let findings = m.get("verify").await;
    assert_eq!(findings["state"], "findings");
    assert_eq!(findings["review"], failed);
    assert_eq!(findings["verdict"]["verdict"], "findings");
    assert_eq!(findings["verdict"]["findings"], leader["findings"]);
    assert_eq!(leader["input"], failed);
    assert_eq!(leader["specification"], m.spec);
    let blocked = m.phase("build", 1, &failed["review_id"]).await;
    assert_eq!(blocked["blocker"], "verify_rework");
    assert_eq!(m.get("merge").await["state"], "waiting");
    m.reject_merge(&failed).await;
    m.assert_trees(&first.commit, &target, INITIAL);
    m.host.case.release("rework");

    let fix = m.worker(2, "total", &first.commit, FIXED).await;
    assert_ne!(fix.attempt["attempt_id"], first.attempt["attempt_id"]);
    assert_ne!(fix.commit, first.commit);
    m.finish(&fix, &first.commit).await;
    let review = m.review(2, &fix.commit, &target).await;
    assert_ne!(review["review_id"], failed["review_id"]);
    m.host.case.release("verify-2");

    let passed = m.wait("verify", "passed").await;
    assert_eq!(passed["review"], review);
    assert_eq!(passed["verdict"]["verdict"], "passed");
    m.phase("in_review", 2, &review["review_id"]).await;
    m.reject_merge(&failed).await;
    let pending = m.get("merge").await;
    assert_eq!(pending["state"], "awaiting_approval");
    assert!(pending["operation_id"].is_null());
    assert_eq!(pending["review_id"], review["review_id"]);
    m.assert_trees(&fix.commit, &target, FIXED);
    assert_eq!(m.target_log(), before);

    let index = fs::read(m.repo.join(".git/index")).unwrap();
    let approve = json!({"request_id":id(), "review_id":review["review_id"]});
    m.command("merge", &approve, 202).await;
    let conflict = m.wait("merge", "needs_attention").await;
    assert_eq!(conflict["review_id"], review["review_id"]);
    assert_eq!(
        conflict["projects"],
        json!([{"project_id":m.project,"state":"conflict",
            "error_code":"merge_conflict","merged_commit":null}])
    );
    m.phase("in_review", 2, &review["review_id"]).await;
    m.command("merge", &approve, 200).await;
    m.reject_merge(&review).await;
    assert_eq!(m.get("merge").await, conflict);
    m.assert_trees(&fix.commit, &target, FIXED);
    assert_eq!(m.target_log(), before);
    assert_eq!(fs::read(m.repo.join(".git/index")).unwrap(), index);

    // Prove an actual overlapping JSON edit independently with merge-tree.
    // commit-tree only creates an object; the peer returns the OID, not a proof.
    let candidate = repair_candidate(&m.repo, &target, &fix.commit);
    fs::write(m.host.case.0.join("candidate"), &candidate).unwrap();
    let repair = json!({"request_id":id(),"review_id":review["review_id"],"project_id":m.project});
    m.command("merge/repair", &repair, 202).await;
    let repaired = m.wait("merge", "awaiting_approval").await;
    assert_ne!(repaired["operation_id"], conflict["operation_id"]);
    assert_eq!(repaired["review_id"], review["review_id"]);
    assert_eq!(repaired["projects"][0]["state"], "pending");
    assert!(repaired["projects"][0]["merged_commit"].is_null());
    m.command("merge/repair", &repair, 200).await;
    assert_eq!(m.get("merge").await, repaired);
    m.phase("in_review", 2, &review["review_id"]).await;
    m.assert_trees(&fix.commit, &target, FIXED);
    assert_eq!(m.target_log(), before);
    assert_eq!(fs::read(m.repo.join(".git/index")).unwrap(), index);

    let fresh = json!({"request_id":id(),"review_id":review["review_id"]});
    m.command("merge", &fresh, 202).await;
    let done = m.wait("merge", "done").await;
    assert_ne!(done["operation_id"], repaired["operation_id"]);
    assert_eq!(done["review_id"], review["review_id"]);
    assert_eq!(
        done["projects"],
        json!([{"project_id":m.project,"state":"merged",
            "merged_commit":candidate,"error_code":null}])
    );
    let terminal = m.phase("done", 2, &review["review_id"]).await;
    m.command("merge", &fresh, 200).await;
    assert_eq!(m.get("merge").await, done);
    assert_eq!(m.get("lifecycle").await, terminal);
    assert_eq!(m.target_log(), format!("{candidate}\n{before}"));
    assert_eq!(head(&m.repo), candidate);
    assert_eq!(
        git(&m.repo, &["show", "-s", "--format=%P", "HEAD"]),
        format!("{target} {}", fix.commit)
    );
    assert_eq!(
        git(&m.repo, &["rev-parse", "HEAD^{tree}"]),
        git(&m.tree, &["rev-parse", "HEAD^{tree}"])
    );
    assert_checkout(&m.repo, "main", &candidate, FIXED);
    m.assert_receipt(&review, &candidate);
    m.host.assert_calls(&review);
    m.host.stop().await;
}

#[tokio::test]
async fn configured_verify_model_is_independent_of_frozen_rework_leader() {
    let mission = Mission::build_mode("independent").await;
    let preferences = mission.host.get("/v1/agent-preferences").await;
    let selected = json!({"configuration":{"agent_id":"mistral-vibe","model":"small","options":{}},
                          "profile_id":null});
    let response = mission
        .host
        .request(
            Method::PUT,
            "/v1/agent-preferences",
            &json!({"request_id":id(),"expected_revision":preferences["revision"],
                "default_selection":preferences["default_selection"],"pinned_agent_ids":[],
                "verify_selection":selected}),
            200,
        )
        .await;
    assert_eq!(response["verify_selection"], selected);
    assert!(response["plan_selection"].is_null());

    let worker = mission.worker(1, "items", &mission.base, INITIAL).await;
    let target = commit(&mission.repo, TARGET, "Independent target tip");
    mission.finish(&worker, &mission.base).await;
    let review = mission.review(1, &worker.commit, &target).await;
    let events = mission.host.case.events();
    let reviewer = events.iter().find(|e| e["label"] == "verify-1").unwrap();
    assert_eq!(reviewer["model"], "small");
    mission.host.case.release("verify-1");
    let leader = mission.gate("rework", "verify").await;
    assert_eq!(leader["model"], "large");
    assert_eq!(leader["input"], review);
    mission.host.case.release("rework");
    mission.host.stop().await;
}

struct Mission {
    host: Host,
    repo: PathBuf,
    tree: PathBuf,
    project: String,
    path: String,
    base: String,
    key: Value,
    spec: Value,
}

struct Worker {
    attempt: Value,
    commit: String,
}

fn assert_checkout(dir: &std::path::Path, branch: &str, oid: &str, text: &str) {
    assert_eq!(git(dir, &["branch", "--show-current"]), branch);
    assert_eq!(head(dir), oid);
    assert_eq!(fs::read_to_string(dir.join("response.json")).unwrap(), text);
    assert_eq!(
        git(dir, &["--no-optional-locks", "status", "--porcelain"]),
        ""
    );
}

impl Mission {
    async fn build() -> Self {
        Self::build_mode("").await
    }

    async fn build_mode(mode: &str) -> Self {
        let case = Case::new();
        fs::write(case.0.join("toolkit-case"), mode).unwrap();
        if mode == "build" {
            case.hold("leader-reply");
        }
        let host = Host::start(case).await;
        let repo = host.case.0.join("API");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "--initial-branch=main"]);
        let base = commit(&repo, "{\"results\": null}\n", "Empty response");
        let registered = host.post("/v1/projects", &json!({"path":repo}), 201).await;
        assert_eq!(registered["root_path"], json!(repo));
        let project = registered["project_id"].as_str().unwrap().to_owned();
        let origin = id();
        host.post(
            "/v1/plan/turns",
            &json!({
                "request_id":origin,
                "text":"Change the empty search response to include items and total."
            }),
            202,
        )
        .await;
        let plan = host
            .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
            .await;
        assert_eq!(plan["turns"][0]["request_id"], origin);
        let query = format!("/v1/mission-proposals?origin_request_id={origin}");
        let proposals = host.poll(&query, |v| v["proposals"][0].is_object()).await;
        let p = &proposals["proposals"][0];
        assert_eq!(p["projects"].as_array().unwrap().len(), 1);
        assert_eq!(p["projects"][0]["project_id"], project);
        assert_eq!(p["projects"][0]["base_commit"], base);
        let approval = format!(
            "/v1/mission-proposals/{}/approval",
            p["proposal_id"].as_str().unwrap()
        );
        let choice = json!({"revision":p["revision"],"leader_selection":{"profile_id":null,
            "configuration":{"agent_id":"mistral-vibe","model":"large","options":{}}}});
        let approved = host.post(&approval, &choice, 201).await;
        let mid = approved["mission"]["mission_id"].as_str().unwrap();
        let path = format!("/v1/missions/{mid}");
        let mission = host
            .poll(&path, |m| m["leader_attempt"]["status"] == "completed")
            .await;
        assert_eq!(mission["phase"], "specify");
        assert_eq!(mission["projects"], p["projects"]);

        let mut save = fixture("specify/save-spec");
        save["request_id"] = json!(id());
        save["content"]["markdown"] =
            json!("# Search\nReturn items and total for an empty result.\n");
        save["content"]["projects"][0] = json!({
            "project_id":project,
            "markdown":"response.json must contain an empty items array and total zero.\n"
        });
        let spec = host
            .request(Method::PUT, &format!("{path}/specification"), &save, 201)
            .await;
        assert_eq!(spec["revision"], 1);
        assert_eq!(spec["mission_id"], mid);
        assert_eq!(spec["content"], save["content"]);
        let mut approve = fixture("specify/approve-spec");
        approve["request_id"] = json!(id());
        approve["revision"] = spec["revision"].clone();
        let pinned = host
            .post(&format!("{path}/specification/approval"), &approve, 200)
            .await;
        assert_eq!(pinned, spec);
        let preview = host.get(&format!("{path}/build-preview")).await;
        assert_eq!(preview["specification"], spec);
        assert_eq!(preview["projects"], p["projects"]);
        assert_eq!(preview["projects"][0]["base_branch"], "refs/heads/main");
        let mut op = fixture("build/approve");
        op["request_id"] = json!(id());
        op["specification_revision"] = spec["revision"].clone();
        op["projects"] = preview["projects"].clone();
        let build = host.post(&format!("{path}/build"), &op, 202).await;
        assert_eq!(build["mission_id"], mid);
        assert_eq!(build["specification_revision"], spec["revision"]);
        assert!(build["build_id"].is_string());
        let key = json!({
            "mission_id": mid, "build_id": build["build_id"], "spec_revision": spec["revision"]
        });
        let tree = host
            .case
            .0
            .join("data/missions")
            .join(mid)
            .join("worktrees")
            .join(&project);
        Self {
            host,
            repo,
            tree,
            project,
            path,
            base,
            key,
            spec,
        }
    }

    async fn get(&self, suffix: &str) -> Value {
        self.host.get(&format!("{}/{suffix}", self.path)).await
    }

    async fn wait(&self, suffix: &str, state: &str) -> Value {
        self.host
            .poll(&format!("{}/{suffix}", self.path), |v| v["state"] == state)
            .await
    }

    async fn gate(&self, label: &str, route: &str) -> Value {
        let file = self.host.case.0.join(format!("reached-{label}"));
        self.host
            .poll(&format!("{}/{route}", self.path), |_| file.exists())
            .await;
        self.host
            .case
            .events()
            .into_iter()
            .find(|row| row["label"] == label)
            .unwrap()
    }

    async fn phase(&self, phase: &str, round: usize, review_id: &Value) -> Value {
        let v = self.get("lifecycle").await;
        assert_eq!(v["build"], self.key);
        assert_eq!(v["phase"], phase, "{v}");
        assert_eq!(v["round"], round);
        assert_eq!(&v["review_id"], review_id);
        assert_eq!(v["resume_required"], false);
        v
    }

    fn target_log(&self) -> String {
        git(
            &self.repo,
            &["reflog", "show", "--format=%H", "refs/heads/main"],
        )
    }

    fn assert_trees(&self, mission: &str, target: &str, text: &str) {
        let mid = self.key["mission_id"].as_str().unwrap();
        let branch = format!("sakti/m/{mid}/{}", self.project);
        assert_checkout(&self.tree, &branch, mission, text);
        assert_checkout(&self.repo, "main", target, TARGET);
    }

    async fn worker(&self, round: usize, slice: &str, base: &str, text: &str) -> Worker {
        let event = self.gate(slice, "work-slices").await;
        let graph = self.get("work-slices").await;
        assert_eq!(graph["build_id"], self.key["build_id"]);
        assert_eq!(graph["graph_state"], "ready");
        assert_eq!(graph["slices"].as_array().unwrap().len(), round);
        let row = &graph["slices"][round - 1];
        assert_eq!(row["id"], slice);
        assert_eq!(row["project_id"], self.project);
        if round == 2 {
            assert_eq!(row["depends_on"], json!(["items"]));
        }
        assert_eq!(row["state"], "prepared");
        assert_eq!(row["attempt"]["base_commit"], base);
        let aid = row["attempt"]["attempt_id"].as_str().unwrap();
        let attempt = json!({"build_id":self.key["build_id"], "project_id":self.project,
            "slice_id":slice, "attempt_id":aid});
        assert_eq!(event["attempt"], attempt);
        assert_eq!(event["build"], self.key);
        assert_eq!(event["specification"], self.spec);
        let dir = self
            .host
            .case
            .0
            .join("data/missions")
            .join(self.key["mission_id"].as_str().unwrap())
            .join("workers")
            .join(aid);
        assert_eq!(event["cwd"], json!(dir));
        let commit = head(&dir);
        assert_eq!(git(&dir, &["show", "-s", "--format=%P", "HEAD"]), base);
        let branch = row["attempt"]["branch"].as_str().unwrap();
        assert_checkout(&dir, branch, &commit, text);
        assert_eq!(head(&self.tree), base);
        self.phase("build", round, &Value::Null).await;
        Worker { attempt, commit }
    }

    async fn finish(&self, worker: &Worker, previous: &str) {
        let slice = worker.attempt["slice_id"].as_str().unwrap();
        let aid = &worker.attempt["attempt_id"];
        let path = format!("{}/work-slices/{slice}/chat", self.path);
        let running = self.host.get(&path).await;
        assert_eq!(&running["attempt_id"], aid);
        assert_eq!(running["replies"][0]["running"], true);
        self.host.case.release(slice);
        let chat = self
            .host
            .poll(&path, |v| v["replies"][0]["running"] == false)
            .await;
        assert_eq!(&chat["attempt_id"], aid);
        assert_eq!(chat["messages"], json!([]));
        assert_eq!(chat["replies"].as_array().unwrap().len(), 1);
        assert_eq!(chat["replies"][0]["error_code"], Value::Null, "{chat}");
        assert_eq!(chat["replies"][0]["text"], format!("Committed {slice}"));
        if chat["chat_state"] == "open" {
            let op = json!({"request_id":id(),"attempt_id":aid});
            self.host.post(&format!("{path}/finish"), &op, 202).await;
        }
        let route = format!("{}/worker-integrations", self.path);
        let integrations = self
            .host
            .poll(&route, |v| {
                v["integrations"].as_array().unwrap().iter().any(|entry| {
                    entry["attempt"] == worker.attempt && entry["state"] == "integrated"
                })
            })
            .await;
        let expected = json!({"key":worker.attempt, "previous_mission_commit":previous,
            "mission_commit":worker.commit});
        let rows = integrations["integrations"].as_array().unwrap();
        assert!(rows.iter().any(|e| e["receipt"] == expected));
        assert_eq!(head(&self.tree), worker.commit);
    }

    async fn review(&self, round: usize, commit: &str, target: &str) -> Value {
        let event = self.gate(&format!("verify-{round}"), "verify").await;
        let status = self.get("verify").await;
        assert_eq!(status["state"], "running");
        assert!(status["verdict"].is_null());
        let review = &status["review"];
        assert!(review["review_id"].is_string());
        self.phase("verify", round, &review["review_id"]).await;
        assert_eq!(review["build"], self.key);
        assert_eq!(review["round"], round);
        assert_eq!(
            review["projects"],
            json!([{"project_id":self.project, "mission_commit":commit,
                "target_branch":"refs/heads/main", "target_commit":target, "merged_commit":null}])
        );
        assert_eq!(&event["input"], review);
        assert_eq!(event["specification"], self.spec);
        self.assert_trees(commit, target, if round == 1 { INITIAL } else { FIXED });
        review.clone()
    }

    async fn command(&self, endpoint: &str, op: &Value, code: u16) {
        let response = self
            .host
            .post(&format!("{}/{endpoint}", self.path), op, code)
            .await;
        assert_eq!(response, json!({"request_id":op["request_id"]}));
    }

    async fn reject_merge(&self, review: &Value) {
        let op = json!({"request_id":id(),"review_id":review["review_id"]});
        let rejected = self
            .host
            .post(&format!("{}/merge", self.path), &op, 409)
            .await;
        assert_eq!(rejected["code"], "stale_state");
    }

    fn assert_receipt(&self, review: &Value, candidate: &str) {
        let db = Connection::open_with_flags(
            self.host.case.database(),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let (total, matching, done): (usize, usize, usize) = db
            .query_row(
                "SELECT count(*), sum(build_id=? AND project_id=? AND review_id=?
                 AND reviewed_mission_commit=? AND merged_commit=?
                 AND target_branch='refs/heads/main'),
                 (SELECT count(*) FROM mission_merge_operations WHERE state='done')
                 FROM lifecycle_merged_projects",
                params![
                    self.key["build_id"].as_str().unwrap(),
                    self.project,
                    review["review_id"].as_str().unwrap(),
                    review["projects"][0]["mission_commit"].as_str().unwrap(),
                    candidate
                ],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((total, matching, done), (1, 1, 1));
    }
}

async fn held_rework(mode: &str) -> Mission {
    let m = Mission::build_mode(mode).await;
    let first = m.worker(1, "items", &m.base, INITIAL).await;
    let target = commit(&m.repo, TARGET, "Concurrent target");
    m.finish(&first, &m.base).await;
    m.review(1, &first.commit, &target).await;
    m.host.case.release("verify-1");
    let event = m.gate("rework", "verify").await;
    assert_eq!(event["mode"], mode);
    let db = Connection::open_with_flags(m.host.case.database(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM lifecycle_rework", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    m
}

#[tokio::test]
async fn negotiated_repair_publishes_once_only_after_the_acknowledged_turn() {
    let m = held_rework("repair").await;
    let before = head(&m.tree);
    m.host.case.release("rework");
    let _fix = m.worker(2, "total", &before, FIXED).await;
    let db = Connection::open_with_flags(m.host.case.database(), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let (count, raw) = db
        .query_row(
            "SELECT count(*),graph_json FROM lifecycle_rework WHERE round=2",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap(),
        json!([{"id":"total","project_id":m.project,"title":"Count",
            "objective":"Add the missing zero total.","depends_on":["items"]}])
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM lifecycle_integrations WHERE slice_id='items'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    m.host.stop().await;
}

#[tokio::test]
async fn negotiated_cancel_conflict_or_missing_candidate_never_falls_back_to_text() {
    for mode in ["cancel", "conflict", "missing"] {
        let m = held_rework(mode).await;
        m.host.case.release("rework");
        let db =
            Connection::open_with_flags(m.host.case.database(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        m.host
            .poll(&format!("{}/verify", m.path), |_| {
                db.query_row(
                    "SELECT state='failed' FROM verify_runs WHERE kind='leader'",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap()
            })
            .await;
        assert_eq!(
            db.query_row("SELECT count(*) FROM lifecycle_rework", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(m.get("lifecycle").await["round"], 1);
        m.host.stop().await;
    }
}

#[tokio::test]
async fn worker_mcp_message_reaches_the_frozen_build_leader_once() {
    let m = Mission::build_mode("build").await;
    let first = m.worker(1, "items", &m.base, INITIAL).await;
    let event = m.gate("leader-reply", "work-slices").await;
    let chat = m.get("work-slices/items/chat").await;
    assert_eq!(chat["attempt_id"], first.attempt["attempt_id"]);
    assert_eq!(chat["messages"].as_array().unwrap().len(), 1);
    assert_eq!(
        chat["messages"][0]["request_id"],
        event["receipt"]["request_id"]
    );
    assert_eq!(chat["messages"][0]["status"], "queued");
    assert_eq!(event["status"]["build_id"], m.key["build_id"]);
    m.host.stop().await;
}
