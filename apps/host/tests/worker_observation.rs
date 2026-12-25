//! Standalone Worker observation against the real migrated Host schema.
//!
//! No scheduler, Git, provider or HTTP listener: every assertion reads the
//! durable evidence `worker.list`, `worker.status` and `worker.read` project.
#![allow(dead_code, unused_imports)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "../src/db/shared.rs"]
mod db;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/missions/lifecycle/mod.rs"]
mod mission_lifecycle;
#[path = "../src/missions/verify/mod.rs"]
mod mission_verify;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
#[path = "../src/missions/integration/mod.rs"]
mod worker_integration;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;

use crate::db::activity::Scope;
use harnesses::catalog;
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const P1: &str = "11111111-1111-4111-8111-111111111111";
const P2: &str = "12121212-1212-4212-8212-121212121212";
const M1: &str = "22222222-2222-4222-8222-222222222222";
const M2: &str = "23232323-2323-4232-8232-232323232323";
const B1: &str = "33333333-3333-4333-8333-333333333333";
const B2: &str = "34343434-3434-4434-8434-343434343434";
const TURN: &str = "55555555-5555-4555-8555-555555555555";
const SPEC: &str = "56565656-5656-4656-8656-565656565656";
const SELECTION: &str = r#"{"profile_id":null,"configuration":{"agent_id":"pi","model":"probe","options":{"thinking":"private"}}}"#;
const BUDGET: usize = 32 * 1024;

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn oid() -> String {
    "a".repeat(40)
}

fn worker_id(mission: &str, slice: &str) -> String {
    harnesses::toolkits::worker_observation::worker_id_for(mission, slice)
}

async fn connect(file: &Path) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(file)
                .create_if_missing(true),
        )
        .await
        .unwrap()
}

struct Fixture {
    root: PathBuf,
    db: SqlitePool,
}

impl Fixture {
    async fn new() -> Self {
        let root = std::env::temp_dir().join(format!("sakti-observe-{}", id()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("host.sqlite3");
        std::fs::File::create(&file).unwrap();
        db::migrate::prepare(&file).await.unwrap();
        let db = connect(&file).await;
        // The report boundary is additive; exercise it even before it ships.
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('subagent_attempts') WHERE name='final_report')",
        )
        .fetch_one(&db)
        .await
        .unwrap()
        {
            sqlx::query("ALTER TABLE subagent_attempts ADD COLUMN final_report TEXT")
                .execute(&db)
                .await
                .unwrap();
        }
        Self { root, db }
    }

    async fn sql(&self, statement: &'static str) {
        sqlx::query(statement).execute(&self.db).await.unwrap();
    }

    async fn project(&self, project: &str, name: &str) {
        sqlx::query("INSERT INTO projects VALUES(?1,?2,?3,?4)")
            .bind(project)
            .bind(name)
            .bind(format!("/private/{project}"))
            .bind(format!("/private/{project}/.git"))
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// The Mission's conversation is its own, so two Missions never share one.
    async fn mission(&self, mission: &str, build: &str, project: &str) {
        sqlx::query("INSERT INTO mission_proposals VALUES(NULL,?1,?1,1)")
            .bind(mission)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_revisions VALUES(?1,1,'{}','[]')")
            .bind(mission)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_approvals VALUES(NULL,?1,?1,1,?1,?2,?3)")
            .bind(mission)
            .bind(json!({"title":"Private mission"}).to_string())
            .bind(SELECTION)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_members VALUES(?1,0,?2,'{}')")
            .bind(mission)
            .bind(project)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT OR IGNORE INTO projects VALUES(?1,?1,?2,?3)")
            .bind(project)
            .bind(format!("/private/{project}"))
            .bind(format!("/private/{project}/.git"))
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO mission_delivery_gate VALUES(?1,1,1,?2)")
            .bind(mission)
            .bind(build)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?1,?2,1,'{}','ready',NULL)")
            .bind(build)
            .bind(mission)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO build_members VALUES(?1,?2,'refs/heads/main',?3,?4,'{}','dir',?5,'ready',NULL)")
            .bind(build)
            .bind(project)
            .bind(oid())
            .bind(format!("sakti/m/{mission}/{project}"))
            .bind(format!("/private/{build}/tree"))
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?1,'build',1,1)",
        )
        .bind(build)
        .execute(&self.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO worker_modes VALUES(?1,'full_access')")
            .bind(build)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn graph(&self, build: &str, slices: &[(&str, &str, &str)]) {
        let slices: Vec<Value> = slices
            .iter()
            .map(|(slice, title, project)| {
                json!({"id":slice,"project_id":project,"title":title,
                       "objective":"Private objective","depends_on":[]})
            })
            .collect();
        sqlx::query("INSERT INTO slice_generations VALUES(?1,?2,'ready',NULL,?3)")
            .bind(build)
            .bind(id())
            .bind(json!({"slices":slices}).to_string())
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// One prepared reservation plus its materialized current Worker attempt.
    async fn worker(
        &self,
        mission: &str,
        build: &str,
        project: &str,
        slice: &str,
        attempt: &str,
        state: &str,
        error: Option<&str>,
    ) {
        sqlx::query(
            "INSERT INTO slice_attempts VALUES(?1,?2,?3,?4,?5,?6,?7,'dir','prepared',NULL)",
        )
        .bind(build)
        .bind(slice)
        .bind(project)
        .bind(attempt)
        .bind(oid())
        .bind(format!("sakti/w/{mission}/{attempt}"))
        .bind(format!("/private/tree/{attempt}"))
        .execute(&self.db)
        .await
        .unwrap();
        self.attempt(build, slice, project, attempt, state, error)
            .await;
        sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?1,?2,?3,?4)")
            .bind(build)
            .bind(slice)
            .bind(project)
            .bind(attempt)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn attempt(
        &self,
        build: &str,
        slice: &str,
        project: &str,
        attempt: &str,
        state: &str,
        error: Option<&str>,
    ) {
        let mission = if build == B1 { M1 } else { M2 };
        sqlx::query(
            "INSERT INTO lifecycle_worker_attempts VALUES(?1,?2,?3,?4,?5,?6,?7,'dir',?8,1,'full_access',?9)",
        )
        .bind(attempt)
        .bind(build)
        .bind(slice)
        .bind(project)
        .bind(oid())
        .bind(format!("sakti/w/{mission}/{attempt}"))
        .bind(format!("/private/tree/{attempt}"))
        .bind(state)
        .bind(error)
        .execute(&self.db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO worker_control(attempt_id,selection_json) VALUES(?1,?2)")
            .bind(attempt)
            .bind(SELECTION)
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// A later attempt for the same Slice replaces only the current binding.
    async fn next_attempt(&self, slice: &str, attempt: &str, state: &str) {
        self.attempt(B1, slice, P1, attempt, state, None).await;
        sqlx::query("UPDATE lifecycle_current_workers SET attempt_id=?2 WHERE slice_id=?1")
            .bind(slice)
            .bind(attempt)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn run(&self, attempt: &str, generation: u32, activity: (i64, i64)) -> String {
        let operation = id();
        sqlx::query("INSERT INTO worker_runs VALUES(?1,?2,?3,'dispatched',1,NULL,NULL,'')")
            .bind(&operation)
            .bind(attempt)
            .bind(generation)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO worker_activity_runs VALUES(?1,?2,?3)")
            .bind(&operation)
            .bind(activity.0)
            .bind(activity.1)
            .execute(&self.db)
            .await
            .unwrap();
        operation
    }

    async fn tool(&self, operation: &str, kind: &str, path: &str, status: &str) {
        sqlx::query("INSERT INTO worker_activity_tools VALUES(?1,1,?2,?3,?4)")
            .bind(operation)
            .bind(kind)
            .bind(path)
            .bind(status)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn report(&self, operation: &str, attempt: &str, text: &str) {
        sqlx::query("INSERT INTO toolkit_worker_reports VALUES(?1,?2,?3)")
            .bind(operation)
            .bind(attempt)
            .bind(json!({"report":text}).to_string())
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn retry(&self, scope: &str, conversation: &str, attempt: &str) {
        sqlx::query(
            "INSERT INTO dispatch_retries(retry_id,scope,conversation,logical_id,attempt_id,
                 attempt_number,not_before_ms,state,failure_code,updated_ms)
             VALUES(?1,?2,?3,?4,?4,2,?5,'scheduled','startup_busy',?5)",
        )
        .bind(id())
        .bind(scope)
        .bind(conversation)
        .bind(attempt)
        .bind(1_700_000_000_000i64)
        .execute(&self.db)
        .await
        .unwrap();
    }

    async fn captain_turn(&self) {
        sqlx::query("INSERT INTO plan_turns(sequence,request_id,status,user_text) VALUES(NULL,?1,'running','list')")
            .bind(TURN)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO plan_answer_selections VALUES(?1,?2,1,0)")
            .bind(TURN)
            .bind(SELECTION)
            .execute(&self.db)
            .await
            .unwrap();
    }

    async fn leader_turn(&self) {
        sqlx::query(
            "INSERT INTO specify_turns(seq,turn_id,mission_id,request_id,prompt,selection,
                 revision_at_submit,state,reply,error,cancel_requested,dispatch_evidence)
             VALUES(NULL,?1,?2,?3,'build','{}',1,'running','',NULL,0,NULL)",
        )
        .bind(SPEC)
        .bind(M1)
        .bind(id())
        .execute(&self.db)
        .await
        .unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    async fn child(
        &self,
        child: &str,
        parent_scope: &str,
        parent: &str,
        conversation: &str,
        preset: &str,
        title: &str,
        status: &str,
        attempt: &str,
        attempt_state: &str,
        started_ms: i64,
        ended_ms: Option<i64>,
        reply: &str,
        r#final: Option<&str>,
    ) {
        sqlx::query(
            "INSERT INTO subagent_runs(id,parent_scope,parent_id,preset,arguments,title,task,reply,
                 status,started_ms,ended_ms)
             VALUES(?1,?2,?3,?4,?5,?6,'task',?7,?8,?9,?10)",
        )
        .bind(child)
        .bind(parent_scope)
        .bind(parent)
        .bind(preset)
        .bind(json!({"preset":preset,"task":title}).to_string())
        .bind(title)
        .bind(reply)
        .bind(status)
        .bind(started_ms)
        .bind(ended_ms)
        .execute(&self.db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO subagent_assignments(child_id,current_attempt,parent_conversation,
                 parent_stamp,assignment_stamp,policy_stamp,selection_json,mounts)
             VALUES(?1,?2,?3,'stamp','stamp','stamp',?4,'[]')",
        )
        .bind(child)
        .bind(attempt)
        .bind(conversation)
        .bind(SELECTION)
        .execute(&self.db)
        .await
        .unwrap();
        self.child_attempt(child, attempt, attempt_state, reply, r#final)
            .await;
    }

    async fn child_attempt(
        &self,
        child: &str,
        attempt: &str,
        state: &str,
        reply: &str,
        r#final: Option<&str>,
    ) {
        sqlx::query(
            "INSERT INTO subagent_attempts(attempt_id,child_id,state,reply,final_report)
             VALUES(?1,?2,?3,?4,?5)",
        )
        .bind(attempt)
        .bind(child)
        .bind(state)
        .bind(reply)
        .bind(r#final)
        .execute(&self.db)
        .await
        .unwrap();
    }

    /// A retry of a child keeps the old attempt readable and moves the owner on.
    async fn next_child_attempt(
        &self,
        child: &str,
        attempt: &str,
        state: &str,
        reply: &str,
        r#final: Option<&str>,
    ) {
        self.child_attempt(child, attempt, state, reply, r#final)
            .await;
        sqlx::query("UPDATE subagent_assignments SET current_attempt=? WHERE child_id=?")
            .bind(attempt)
            .bind(child)
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// A Mission explicitly links one Explore Worker and pins one attempt, as
    /// proposal approval records it.
    async fn link(&self, mission: &str, worker: &str, attempt: &str) {
        sqlx::query(
            "INSERT INTO mission_explore_reports(mission_id,worker_id,attempt_id)
             VALUES(?1,?2,?3)",
        )
        .bind(mission)
        .bind(worker)
        .bind(attempt)
        .execute(&self.db)
        .await
        .unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    async fn observe(
        &self,
        scope: Scope,
        parent: &str,
        mission: Option<&str>,
        projects: &[String],
        name: &str,
        args: Value,
    ) -> Value {
        harnesses::toolkits::worker_observation::observe(
            &self.root, scope, parent, mission, projects, name, args,
        )
        .await
        .unwrap()
    }

    async fn list(&self, parent: &str, projects: &[String]) -> Value {
        self.observe(
            Scope::Plan,
            parent,
            None,
            projects,
            "worker.list",
            json!({}),
        )
        .await
    }

    async fn leader_list(&self, cursor: Option<&str>) -> Value {
        let args = match cursor {
            Some(cursor) => json!({"cursor":cursor}),
            None => json!({}),
        };
        self.observe(Scope::Specify, SPEC, Some(M1), &[], "worker.list", args)
            .await
    }

    async fn status(&self, worker: &str) -> Value {
        self.observe(
            Scope::Specify,
            SPEC,
            Some(M1),
            &[],
            "worker.status",
            json!({"worker_id":worker}),
        )
        .await
    }

    async fn captain_status(&self, projects: &[String], worker: &str) -> Value {
        self.observe(
            Scope::Plan,
            TURN,
            None,
            projects,
            "worker.status",
            json!({"worker_id":worker}),
        )
        .await
    }

    async fn read(&self, args: Value) -> Value {
        self.observe(Scope::Specify, SPEC, Some(M1), &[], "worker.read", args)
            .await
    }

    /// Every page of one report, asserting each envelope fits the budget.
    async fn read_all(&self, worker: &str) -> (Value, Vec<String>) {
        let mut args = json!({"worker_id":worker});
        let mut pages = Vec::new();
        loop {
            let page = self.read(args.clone()).await;
            assert!(page["error"].is_null(), "report page rejected: {page}");
            assert!(
                page.to_string().len() <= BUDGET,
                "a page must fit the Code Mode budget: {}",
                page.to_string().len()
            );
            pages.push(page["text"].as_str().unwrap_or_default().to_owned());
            match page["next_cursor"].as_str() {
                Some(cursor) => args = json!({"worker_id":worker,"cursor":cursor}),
                None => return (page, pages),
            }
            assert!(pages.len() < 64, "the report never ended: {page}");
        }
    }
}

fn find<'a>(page: &'a Value, worker: &str) -> &'a Value {
    page["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["worker_id"] == worker)
        .unwrap_or(&Value::Null)
}

#[tokio::test]
async fn list_orders_open_work_first_and_pages_tied_timestamps_without_loss() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    let mut slices = Vec::new();
    for index in 0..21 {
        slices.push((format!("slice-{index:02}"), format!("Slice {index}")));
    }
    let slices: Vec<(&str, &str, &str)> = slices
        .iter()
        .map(|(slice, title)| (slice.as_str(), title.as_str(), P1))
        .collect();
    f.graph(B1, &slices).await;
    f.leader_turn().await;
    let first = f.leader_list(None).await;
    let workers = first["workers"].as_array().unwrap();
    assert_eq!(workers.len(), 20);
    let cursor = first["next_cursor"].as_str().unwrap();
    let second = f.leader_list(Some(cursor)).await;
    let second = second["workers"].as_array().unwrap();
    assert_eq!(second.len(), 1);
    // Tied timestamps resume strictly after the last key, not by offset.
    assert!(second[0]["worker_id"].as_str() > workers[19]["worker_id"].as_str());
    let mut seen: Vec<&str> = workers
        .iter()
        .chain(second)
        .map(|worker| worker["worker_id"].as_str().unwrap())
        .collect();
    let total = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(total, 21);
    assert_eq!(seen.len(), 21);
    assert!(workers.iter().all(|worker| worker["state"] == "queued"));
    // The last page has no continuation.
    assert_eq!(
        f.leader_list(Some("v1.l.AAAA.BBBB")).await,
        json!({"error":"stale_cursor"})
    );
}

#[tokio::test]
async fn captain_sees_only_its_own_children_and_exactly_granted_missions() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.mission(M2, B2, P2).await;
    f.graph(B1, &[("api", "API Worker", P1)]).await;
    f.graph(B2, &[("api", "Foreign API", P2)]).await;
    let mine = id();
    let foreign = id();
    f.worker(M1, B1, P1, "api", &mine, "running", None).await;
    f.worker(M2, B2, P2, "api", &foreign, "running", None).await;
    let run = f.run(&mine, 1, (10, 20)).await;
    f.tool(&run, "command", "src/api.rs", "completed").await;
    f.captain_turn().await;
    let child = id();
    f.child(
        &child,
        "plan",
        TURN,
        "captain",
        "explore",
        "Trace the API",
        "running",
        &id(),
        "executing",
        30,
        None,
        "progress",
        None,
    )
    .await;

    let mine_id = worker_id(M1, "api");
    let foreign_id = worker_id(M2, "api");
    assert_ne!(
        mine_id, foreign_id,
        "the same Slice ID in two Missions is two Workers"
    );
    assert_ne!(mine_id, "api", "the handle is opaque, not the Slice ID");

    // An empty explicit scope still shows the Captain's own children.
    let empty = f.list(TURN, &[]).await;
    assert_eq!(empty["workers"].as_array().unwrap().len(), 1);
    assert_eq!(empty["workers"][0]["worker_id"], child);
    assert_eq!(empty["workers"][0]["kind"], "explore");
    assert_eq!(empty["workers"][0]["state"], "running");
    assert_eq!(
        f.captain_status(&[], &mine_id).await,
        json!({"error":"denied"})
    );

    // The granted Mission is visible; the other one is not, even by leaked ID.
    let projects = vec![P1.to_owned()];
    let page = f.list(TURN, &projects).await;
    assert_eq!(page["workers"].as_array().unwrap().len(), 2);
    assert_eq!(find(&page, &mine_id)["state"], "running");
    assert_eq!(find(&page, &mine_id)["title"], "API Worker");
    assert_eq!(find(&page, &mine_id)["slice_id"], "api");
    assert_eq!(find(&page, &mine_id)["mission_id"], M1);
    assert_eq!(find(&page, &child)["kind"], "explore");
    assert_eq!(find(&page, &foreign_id), &Value::Null);
    assert_eq!(
        f.captain_status(&projects, &foreign_id).await,
        json!({"error":"denied"})
    );
    assert_eq!(
        f.captain_status(&projects, &mine_id).await["state"],
        "running"
    );

    // A scope naming no member Project authorizes no Mission.
    assert_eq!(
        f.list(TURN, &[id()]).await["workers"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "only the Captain's own child remains"
    );
    // The Leader sees its own Mission and its own children only.
    f.leader_turn().await;
    let leader = f.leader_list(None).await;
    assert_eq!(leader["workers"].as_array().unwrap().len(), 1);
    assert_eq!(find(&leader, &mine_id)["attempt_id"], mine);
}

#[tokio::test]
async fn status_reports_approval_retry_takeover_and_pending_integration() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.graph(B1, &[("api", "API Worker", P1), ("web", "Web Worker", P1)])
        .await;
    f.leader_turn().await;
    let api = id();
    let web = id();
    f.worker(M1, B1, P1, "api", &api, "waiting_permission", None)
        .await;
    f.worker(M1, B1, P1, "web", &web, "completed", None).await;
    let api_run = f.run(&api, 1, (100, 200)).await;
    f.tool(&api_run, "edit", "src/api.rs", "running").await;
    let web_run = f.run(&web, 1, (100, 200)).await;
    f.report(&web_run, &web, "all done").await;
    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?1,?2)")
        .bind(&web)
        .bind(oid())
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO worker_permissions VALUES(?1,?2,?3,'needs edit',NULL,NULL)")
        .bind(id())
        .bind(&api)
        .bind(&api_run)
        .execute(&f.db)
        .await
        .unwrap();

    let api_id = worker_id(M1, "api");
    let web_id = worker_id(M1, "web");
    let approval = f.status(&api_id).await;
    assert_eq!(approval["state"], "waiting_for_approval");
    assert_eq!(approval["blocker"], json!({"code":"approval_required"}));
    assert_eq!(approval["attempt_id"], api);
    assert_eq!(
        approval["provider"],
        json!({"agent_id":"pi","model":"probe"})
    );
    assert_eq!(
        approval["progress"],
        json!({"kind":"edit","path":"src/api.rs","status":"running"})
    );
    assert_eq!(approval["started_ms"], 100);
    assert_eq!(approval["last_activity_ms"], 200);
    assert_eq!(approval["integration"], json!("pending"));
    assert_eq!(approval["report"], json!({"available":false,"bytes":0}));
    assert_eq!(approval["active"], true);
    assert!(approval["observed_at_ms"].as_u64().unwrap() > 200);

    // Completion of the Worker is not integration of the Slice.
    let done = f.status(&web_id).await;
    assert_eq!(done["state"], "completed");
    assert_eq!(done["active"], false);
    assert_eq!(done["integration"], json!("pending"));
    assert_eq!(
        done["report"],
        json!({"available":true,"bytes":"all done".len()})
    );

    // A retry never relabels terminal work.
    f.retry("worker", &web, &web).await;
    assert_eq!(f.status(&web_id).await["state"], "completed");

    // A Leader takeover is reflected as its own active state.
    sqlx::query("INSERT INTO work_slice_takeovers(build_id,slice_id,project_id,attempt_id,prior_version,fenced_version,reason,state) VALUES(?1,'web',?2,?3,1,2,'blocked','active')")
        .bind(B1)
        .bind(P1)
        .bind(&web)
        .execute(&f.db)
        .await
        .unwrap();
    let takeover = f.status(&web_id).await;
    assert_eq!(takeover["state"], "leader_takeover");
    assert_eq!(
        takeover["takeover"],
        json!({"owner":"leader","state":"active"})
    );
    assert_eq!(takeover["active"], true);

    // An integrated Slice is distinct again.
    sqlx::query("INSERT INTO lifecycle_integrations VALUES(?1,'web',?2,?3,?4,?5)")
        .bind(B1)
        .bind(P1)
        .bind(&web)
        .bind(oid())
        .bind(oid())
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(f.status(&web_id).await["integration"], json!("integrated"));
}

#[tokio::test]
async fn retry_evidence_never_claims_a_stall() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.graph(B1, &[("api", "API Worker", P1)]).await;
    f.leader_turn().await;
    let api = id();
    f.worker(M1, B1, P1, "api", &api, "running", None).await;
    f.retry("worker", &api, &api).await;
    let api_id = worker_id(M1, "api");
    let status = f.status(&api_id).await;
    assert_eq!(status["state"], "retrying");
    assert_eq!(
        status["retry"],
        json!({"attempt_number":2,"not_before_ms":1_700_000_000_000i64,
               "state":"scheduled","failure_code":"startup_busy"})
    );
    // A quiet Worker with no observed activity is unknown, never a stall.
    f.sql("DELETE FROM dispatch_retries").await;
    let quiet = f.status(&api_id).await;
    assert_eq!(quiet["state"], "running");
    assert_eq!(quiet["progress"], Value::Null);
    assert_eq!(quiet["last_activity_ms"], Value::Null);
    assert_eq!(quiet["started_ms"], Value::Null);
    assert_eq!(quiet["retry"], Value::Null);
}

#[tokio::test]
async fn explore_report_pages_stay_pinned_to_their_attempt() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.leader_turn().await;
    let child = id();
    let attempt = id();
    let head = "Rapport: 東京の API — 𝄞\n".repeat(900);
    let tail = "\nFINAL-FINDING: the cache is keyed by (worker, attempt).";
    let report = format!("{head}{tail}");
    assert!(
        report.len() > 2 * 12 * 1024,
        "the report spans several pages: {}",
        report.len()
    );
    f.child(
        &child,
        "specify",
        SPEC,
        M1,
        "explore",
        "Trace the API",
        "completed",
        &attempt,
        "completed",
        10,
        Some(20),
        "progress only",
        Some(&report),
    )
    .await;

    let (last, pages) = f.read_all(&child).await;
    assert!(pages.len() >= 3);
    assert_eq!(pages.concat(), report);
    assert!(pages.concat().ends_with(tail));
    assert_eq!(last["attempt_id"], attempt);
    assert_eq!(last["source"], "report");
    assert_eq!(last["truncated"], false);

    // A newer attempt never answers the older cursor; the pinned one still does.
    let first = f.read(json!({"worker_id":child})).await;
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    let next = id();
    f.next_child_attempt(&child, &next, "executing", "new attempt", None)
        .await;
    let second = f.read(json!({"worker_id":child,"cursor":cursor})).await;
    assert_eq!(second["attempt_id"], attempt);
    let first_text = first["text"].as_str().unwrap();
    let second_text = second["text"].as_str().unwrap();
    assert!(report[first_text.len()..].starts_with(second_text));
    assert_eq!(
        f.read(json!({"worker_id":child,"attempt_id":attempt}))
            .await["text"],
        first["text"]
    );
    assert_eq!(
        f.read(json!({"worker_id":child,"attempt_id":next,"cursor":cursor}))
            .await,
        json!({"error":"stale_cursor"})
    );
    // A fresh read defaults to the current attempt.
    assert_eq!(f.read(json!({"worker_id":child})).await["attempt_id"], next);
    assert_eq!(
        f.read(json!({"worker_id":child})).await["source"],
        "partial"
    );
    // The partial source is labelled, never presented as a final report.
    assert_eq!(
        f.read(json!({"worker_id":child})).await["text"],
        "new attempt"
    );

    // Malformed, foreign and stale cursors fail closed.
    for bad in ["v1", "v1.r.x", "not-a-cursor", "v1.r.AAAA.BBBB"] {
        assert_eq!(
            f.read(json!({"worker_id":child,"cursor":bad})).await,
            json!({"error":"stale_cursor"}),
            "{bad}"
        );
    }
    assert_eq!(
        f.read(json!({"worker_id":child,"cursor":&"x".repeat(600)}))
            .await,
        json!({"error":"invalid_selector"})
    );
    // An older Worker beyond the list window is still readable by its own ID.
    let other = id();
    f.child(
        &other,
        "specify",
        SPEC,
        M1,
        "explore",
        "Other",
        "completed",
        &id(),
        "completed",
        5,
        Some(6),
        "other report",
        None,
    )
    .await;
    assert_eq!(
        f.read(json!({"worker_id":other})).await["text"],
        "other report"
    );
}

#[tokio::test]
async fn a_report_that_changes_under_its_cursor_is_stale_not_spliced() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.leader_turn().await;
    let child = id();
    let attempt = id();
    let live = "progress ".repeat(4_000);
    f.child(
        &child,
        "specify",
        SPEC,
        M1,
        "explore",
        "Trace the API",
        "running",
        &attempt,
        "executing",
        10,
        None,
        &live,
        None,
    )
    .await;
    let first = f.read(json!({"worker_id":child})).await;
    assert_eq!(first["source"], "partial");
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();
    let longer = format!("{live}more progress");
    sqlx::query("UPDATE subagent_attempts SET reply=?2 WHERE attempt_id=?1")
        .bind(&attempt)
        .bind(&longer)
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(
        f.read(json!({"worker_id":child,"cursor":cursor})).await,
        json!({"error":"stale_cursor"}),
        "a growing preview never splices two texts"
    );
    // Reusing a cursor for another authorized Worker is stale, not foreign data.
    let other = id();
    f.child(
        &other,
        "specify",
        SPEC,
        M1,
        "explore",
        "Other",
        "completed",
        &id(),
        "completed",
        10,
        Some(20),
        "other",
        None,
    )
    .await;
    assert_eq!(
        f.read(json!({"worker_id":other,"cursor":cursor})).await,
        json!({"error":"stale_cursor"})
    );
}

#[tokio::test]
async fn build_report_pages_and_partial_output_keep_diagnostics_apart() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.graph(B1, &[("api", "API Worker", P1), ("web", "Web Worker", P1)])
        .await;
    f.leader_turn().await;
    let api = id();
    let web = id();
    f.worker(M1, B1, P1, "api", &api, "completed", None).await;
    f.worker(
        M1,
        B1,
        P1,
        "web",
        &web,
        "failed",
        Some("provider_secret_detail"),
    )
    .await;
    let api_run = f.run(&api, 1, (1, 2)).await;
    let text = format!("{}FINAL-FINDING: kept whole", "é".repeat(15_000));
    f.report(&api_run, &api, &text).await;
    let web_run = f.run(&web, 2, (3, 4)).await;
    sqlx::query("UPDATE worker_runs SET output=?2 WHERE operation_id=?1")
        .bind(&web_run)
        .bind("partial before failure")
        .execute(&f.db)
        .await
        .unwrap();

    let api_id = worker_id(M1, "api");
    let (last, pages) = f.read_all(&api_id).await;
    assert!(pages.concat() == text, "the report changed while paging");
    assert_eq!(last["source"], "report");
    assert_eq!(last["truncated"], false);

    let web_id = worker_id(M1, "web");
    let partial = f.read(json!({"worker_id":web_id})).await;
    assert_eq!(partial["source"], "partial_output");
    assert_eq!(partial["text"], "partial before failure");
    // An unknown provider error is never reflected, and stays outside the text.
    assert_eq!(partial["diagnostic"], json!({"code":"needs_attention"}));
    assert_eq!(
        f.status(&web_id).await["blocker"],
        json!({"code":"needs_attention"})
    );

    // A newer attempt answers a fresh read, and the older one stays addressable.
    let newer = id();
    f.next_attempt("api", &newer, "running").await;
    let newer_run = f.run(&newer, 1, (5, 6)).await;
    f.report(&newer_run, &newer, "second attempt report").await;
    assert_eq!(f.status(&api_id).await["attempt_id"], newer);
    assert_eq!(
        f.read(json!({"worker_id":api_id})).await["text"],
        "second attempt report"
    );
    assert_eq!(
        f.status(&api_id).await["state"],
        "running",
        "a newer attempt is its own state"
    );
}

#[tokio::test]
async fn observation_is_read_only_closed_by_default_and_never_mutates() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.graph(B1, &[("api", "API Worker", P1)]).await;
    f.leader_turn().await;
    let api = id();
    f.worker(M1, B1, P1, "api", &api, "running", None).await;
    let api_id = worker_id(M1, "api");

    // A writer connection proves no observation call committed anything.
    let watcher = connect(&f.root.join("host.sqlite3")).await;
    let before: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&watcher)
        .await
        .unwrap();
    for _ in 0..3 {
        f.leader_list(None).await;
        f.status(&api_id).await;
        f.read(json!({"worker_id":api_id})).await;
        f.observe(
            Scope::Plan,
            TURN,
            None,
            &[P1.to_owned()],
            "worker.list",
            json!({}),
        )
        .await;
    }
    let after: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&watcher)
        .await
        .unwrap();
    assert_eq!(before, after, "observation never writes");

    // Every unsupported scope and every unproven parent turn fails closed.
    for scope in [
        Scope::Worker,
        Scope::Verify,
        Scope::Subagent,
        Scope::Onboarding,
    ] {
        assert_eq!(
            f.observe(scope, SPEC, Some(M1), &[], "worker.list", json!({}))
                .await,
            json!({"error":"denied"}),
            "{}",
            scope.key()
        );
    }
    assert_eq!(
        f.list(&id(), &[P1.to_owned()]).await,
        json!({"error":"denied"})
    );
    assert_eq!(
        f.observe(Scope::Specify, SPEC, None, &[], "worker.list", json!({}))
            .await,
        json!({"error":"denied"}),
        "the Leader needs its exact Mission"
    );
    assert_eq!(
        f.observe(
            Scope::Specify,
            &id(),
            Some(M1),
            &[],
            "worker.list",
            json!({})
        )
        .await,
        json!({"error":"denied"}),
        "an unknown specify turn authorizes nothing"
    );
    assert_eq!(
        f.observe(
            Scope::Specify,
            SPEC,
            Some(&id()),
            &[],
            "worker.list",
            json!({})
        )
        .await,
        json!({"error":"denied"}),
        "another Mission's turn authorizes nothing"
    );
    // Selectors are exact, and an unknown Worker answers like a foreign one.
    assert_eq!(
        f.observe(
            Scope::Specify,
            SPEC,
            Some(M1),
            &[],
            "worker.list",
            json!({"worker_id":"x"})
        )
        .await,
        json!({"error":"invalid_selector"})
    );
    assert_eq!(f.status("not-a-worker").await, json!({"error":"denied"}));
    assert_eq!(f.status(&id()).await, json!({"error":"denied"}));
    assert_eq!(
        f.observe(
            Scope::Specify,
            SPEC,
            Some(M1),
            &[],
            "worker.evict",
            json!({})
        )
        .await,
        json!({"error":"invalid_selector"})
    );
    // The store is never created on demand.
    let missing = std::env::temp_dir().join(format!("sakti-observe-missing-{}", id()));
    std::fs::create_dir(&missing).unwrap();
    assert!(
        harnesses::toolkits::worker_observation::observe(
            &missing,
            Scope::Specify,
            SPEC,
            Some(M1),
            &[],
            "worker.list",
            json!({})
        )
        .await
        .is_err()
    );
    assert!(!missing.join("host.sqlite3").exists());
    let _ = std::fs::remove_dir_all(missing);
}

#[tokio::test]
async fn leader_reads_linked_explore_reports_across_the_captain_boundary() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.captain_turn().await;
    f.leader_turn().await;
    let child = id();
    let attempt = id();
    let report = format!(
        "{}FINAL-FINDING: linked across the boundary",
        "linked report line\n".repeat(900)
    );
    assert!(report.len() > 12 * 1024, "the report spans pages");
    f.child(
        &child,
        "plan",
        TURN,
        "captain",
        "explore",
        "Trace the API",
        "completed",
        &attempt,
        "completed",
        10,
        Some(20),
        "progress only",
        Some(&report),
    )
    .await;

    // Without an explicit link the Captain's child is not the Leader's.
    assert_eq!(
        f.leader_list(None).await["workers"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(f.status(&child).await, json!({"error":"denied"}));
    assert_eq!(
        f.read(json!({"worker_id":child})).await,
        json!({"error":"denied"})
    );

    f.link(M1, &child, &attempt).await;
    let page = f.leader_list(None).await;
    let workers = page["workers"].as_array().unwrap();
    assert_eq!(workers.len(), 1);
    assert_eq!(workers[0]["worker_id"], child);
    assert_eq!(workers[0]["kind"], "explore");
    assert_eq!(workers[0]["title"], "Trace the API");
    assert_eq!(workers[0]["state"], "completed");
    assert_eq!(workers[0]["mission_id"], M1);
    assert_eq!(workers[0]["attempt_id"], attempt);
    assert_eq!(
        f.leader_list(Some("v1.l.AAAA.BBBB")).await,
        json!({"error":"stale_cursor"})
    );

    let status = f.status(&child).await;
    assert_eq!(status["attempt_id"], attempt);
    assert_eq!(status["state"], "completed");
    assert_eq!(status["mission_id"], M1);
    assert_eq!(
        status["report"],
        json!({"available":true,"bytes":report.len()})
    );
    assert_eq!(status["progress"]["preview"], "progress only");

    let (last, pages) = f.read_all(&child).await;
    assert!(pages.len() >= 2);
    assert_eq!(pages.concat(), report);
    assert_eq!(last["attempt_id"], attempt);
    assert_eq!(last["source"], "report");

    // The link does not widen the Captain's own view of the same child.
    let captain = f.list(TURN, &[P1.to_owned()]).await;
    let own: Vec<&Value> = captain["workers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|worker| worker["worker_id"] == child)
        .collect();
    assert_eq!(own.len(), 1, "a linked child is listed once: {captain}");
    assert_eq!(own[0]["mission_id"], Value::Null);
}

#[tokio::test]
async fn a_linked_record_pins_one_attempt_against_a_newer_one() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.leader_turn().await;
    let child = id();
    let pinned = id();
    let newer = id();
    let report = format!(
        "{}FINAL-FINDING: pinned to the completed attempt",
        "pinned report line\n".repeat(700)
    );
    f.child(
        &child,
        "plan",
        TURN,
        "captain",
        "explore",
        "Trace the API",
        "completed",
        &pinned,
        "completed",
        10,
        Some(20),
        "progress only",
        Some(&report),
    )
    .await;
    f.next_child_attempt(&child, &newer, "executing", "newer progress", None)
        .await;

    f.link(M1, &child, &pinned).await;
    let status = f.status(&child).await;
    assert_eq!(status["attempt_id"], pinned, "status reads the pin");
    assert_eq!(status["state"], "completed");
    assert_eq!(
        status["progress"]["preview"], "progress only",
        "progress belongs to the pinned attempt"
    );

    let first = f.read(json!({"worker_id":child})).await;
    assert_eq!(first["attempt_id"], pinned);
    assert_eq!(first["source"], "report");
    assert_eq!(first["truncated"], true);
    let cursor = first["next_cursor"].as_str().unwrap().to_owned();

    // A caller-supplied attempt never redirects the pinned record.
    let redirected = f.read(json!({"worker_id":child,"attempt_id":newer})).await;
    assert_eq!(redirected["attempt_id"], pinned);
    assert_eq!(redirected["text"], first["text"]);
    // A cursor and an attempt that disagree are stale, never spliced.
    assert_eq!(
        f.read(json!({"worker_id":child,"attempt_id":newer,"cursor":cursor}))
            .await,
        json!({"error":"stale_cursor"})
    );

    let (last, pages) = f.read_all(&child).await;
    assert_eq!(pages.concat(), report);
    assert_eq!(last["attempt_id"], pinned);
    assert_eq!(last["source"], "report");

    // A link never exposes an attempt that has not completed: it fails closed
    // instead of borrowing the newer run's progress.
    let unfinished = id();
    let live = id();
    f.child(
        &unfinished,
        "plan",
        TURN,
        "captain",
        "explore",
        "Unfinished trace",
        "running",
        &live,
        "executing",
        30,
        None,
        "still running",
        None,
    )
    .await;
    f.link(M1, &unfinished, &live).await;
    assert_eq!(f.status(&unfinished).await, json!({"error":"denied"}));
    assert_eq!(
        f.read(json!({"worker_id":unfinished})).await,
        json!({"error":"denied"})
    );
    let page = f.leader_list(None).await;
    assert_eq!(find(&page, &unfinished), &Value::Null);
    assert_eq!(find(&page, &child)["attempt_id"], pinned);
}

#[tokio::test]
async fn a_link_to_another_mission_stays_denied() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.mission(M2, B2, P2).await;
    f.leader_turn().await;
    let child = id();
    let attempt = id();
    f.child(
        &child,
        "plan",
        TURN,
        "captain",
        "explore",
        "Foreign trace",
        "completed",
        &attempt,
        "completed",
        10,
        Some(20),
        "foreign progress",
        Some("FOREIGN REPORT"),
    )
    .await;
    f.link(M2, &child, &attempt).await;

    assert_eq!(
        f.leader_list(None).await["workers"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(f.status(&child).await, json!({"error":"denied"}));
    assert_eq!(
        f.read(json!({"worker_id":child})).await,
        json!({"error":"denied"})
    );
    // Nor does a cursor issued for the Leader's own scope reach it.
    assert_eq!(
        f.read(json!({"worker_id":child,"cursor":"v1.r.AAAA.BBBB"}))
            .await,
        json!({"error":"stale_cursor"})
    );

    // The same Worker linked to the live Mission is visible.
    f.link(M1, &child, &attempt).await;
    assert_eq!(f.status(&child).await["attempt_id"], attempt);
    assert_eq!(f.status(&child).await["mission_id"], M1);
    assert_eq!(
        f.leader_list(None).await["workers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_linked_legacy_partial_report_keeps_its_truthful_label() {
    let f = Fixture::new().await;
    f.mission(M1, B1, P1).await;
    f.leader_turn().await;
    let child = id();
    let attempt = id();
    f.child(
        &child,
        "plan",
        TURN,
        "captain",
        "explore",
        "Legacy trace",
        "completed",
        &attempt,
        "completed",
        10,
        Some(20),
        "the only durable text",
        None,
    )
    .await;
    f.link(M1, &child, &attempt).await;

    let status = f.status(&child).await;
    assert_eq!(status["attempt_id"], attempt);
    assert_eq!(status["state"], "completed");
    assert_eq!(status["report"]["available"], true);

    let page = f.read(json!({"worker_id":child})).await;
    assert_eq!(
        page["source"], "partial",
        "a stored preview is never relabelled a report"
    );
    assert_eq!(page["text"], "the only durable text");
    assert_eq!(page["attempt_id"], attempt);
    assert_eq!(page["truncated"], false);
    assert_eq!(page["next_cursor"], Value::Null);
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
