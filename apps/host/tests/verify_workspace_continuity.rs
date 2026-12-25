//! Production Host/HTTP/SQLite/Git and real helper/CodeDB. Only the external
//! model is a controlled Pi wire peer. The fixture has no user credentials.
#[allow(dead_code)]
mod agent_toolkits_fixtures;
#[allow(dead_code)]
mod support;
use agent_toolkits_fixtures::Host;
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
use support::{Case, MISSION, git, id};

const LIST: &str = "/v1/workspace/recovery";
const POST: &str = "/v1/workspace/recovery/resume-all";
fn stamp(p: &Path) -> String {
    let m = fs::metadata(p).unwrap();
    format!("{}:{}", m.dev(), m.ino())
}
fn prompts(c: &Case) -> usize {
    fs::read_to_string(c.0.join("verify-wire.jsonl"))
        .unwrap_or_default()
        .lines()
        .count()
}
fn tag(c: &Case, name: &str) {
    fs::write(c.0.join(name), "").unwrap();
}
fn req(t: &Value) -> Value {
    json!({"request_id":id(),"items":[{"scope":"verify","mission_id":t["mission_id"],"attempt_id":t["attempt_id"]}]})
}
async fn db(c: &Case) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(c.database())
                .foreign_keys(true),
        )
        .await
        .unwrap()
}

async fn fixture(stop: &str) -> (Case, Host) {
    let case = Case::new();
    let mission = case.seed_with_checkouts(false);
    let mid = mission["mission_id"].as_str().unwrap();
    let python = fs::read_link(case.0.join("python3")).unwrap();
    let exe = case.0.join("onboarding-pi-peer");
    fs::write(
        &exe,
        format!(
            "#!{}\n{}",
            python.display(),
            include_str!("verify_workspace_continuity_fixtures/pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let profile = case.0.join(".pi/agent");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("models.json"),
        json!({"providers":{"fixture":{"baseUrl":"http://127.0.0.1:1/v1",
        "api":"openai-completions","apiKey":"local-fixture","models":[{"id":"a","name":"a"}]}}})
        .to_string(),
    )
    .unwrap();
    let h = Host::start(&case).await;
    assert_eq!(
        h.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    h.stop().await;

    // Install an already approved Build fixture with real retained worktrees and
    // completed integration receipts. The operation under test is independent Verify.
    let pool = db(&case).await;
    let mut tx = pool.begin().await.unwrap();
    let bid = id();
    let rev: i64 = sqlx::query_scalar(
        "SELECT coalesce(max(revision),0)+1 FROM specify_revisions WHERE mission_id=?",
    )
    .bind(mid)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let content = json!({"markdown":"Review the exact source change.","projects":[]});
    let spec = json!({"mission_id":mid,"revision":rev,"origin":"user","source_turn_id":null,"content":content});
    sqlx::query(
        "INSERT INTO specify_revisions(mission_id,revision,origin,content) VALUES(?,?,'user',?)",
    )
    .bind(mid)
    .bind(rev)
    .bind(content.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO specify_approvals VALUES(?,?)")
        .bind(mid)
        .bind(rev)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO mission_delivery_gate(mission_id,spec_revision,approved_revision,build_id) VALUES(?,?,?,?)
        ON CONFLICT(mission_id) DO UPDATE SET spec_revision=excluded.spec_revision,approved_revision=excluded.approved_revision,build_id=excluded.build_id")
        .bind(mid)
        .bind(rev)
        .bind(rev)
        .bind(&bid)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,?,?,'ready',NULL)")
        .bind(&bid)
        .bind(mid)
        .bind(rev)
        .bind(spec.to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_state(build_id,phase,round,version) VALUES(?,'build',1,1)")
        .bind(&bid)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT OR REPLACE INTO agent_role_preferences VALUES('verify',?)")
        .bind(json!({"configuration":{"agent_id":"pi","model":"fixture/a","options":{}},"profile_id":null}).to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    let mut slices = Vec::new();
    let mut attempts = Vec::new();
    for (n, p) in mission["projects"].as_array().unwrap().iter().enumerate() {
        let pid = p["project_id"].as_str().unwrap();
        let name = p["name"].as_str().unwrap();
        let base = p["base_commit"].as_str().unwrap();
        let repo = case.0.join(name);
        let work = case
            .0
            .join("data/missions")
            .join(mid)
            .join("worktrees")
            .join(pid);
        fs::create_dir_all(work.parent().unwrap()).unwrap();
        let branch = format!("sakti/m/{mid}/{pid}");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-qb",
                &branch,
                work.to_str().unwrap(),
                base,
            ],
        );
        fs::write(work.join("source.txt"), "reviewed fixture\n").unwrap();
        git(&work, &["commit", "-qam", "candidate"]);
        let tip = git(&work, &["rev-parse", "HEAD"]);
        let common = repo.join(".git");
        let loc =
            json!({"root":repo,"common":common,"root_id":stamp(&repo),"common_id":stamp(&common)});
        sqlx::query(
            "INSERT INTO build_members VALUES(?,?,'refs/heads/main',?,?,?,?,?,'ready',NULL)",
        )
        .bind(&bid)
        .bind(pid)
        .bind(base)
        .bind(&branch)
        .bind(loc.to_string())
        .bind(stamp(&work))
        .bind(work.to_str().unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
        let slice = format!("review-{n}");
        let attempt = id();
        slices.push(json!({"id":slice,"title":"Review","objective":"Check fixture","project_id":pid,"depends_on":[]}));
        let worker = case
            .0
            .join("data/missions")
            .join(mid)
            .join("workers")
            .join(&attempt);
        fs::create_dir_all(worker.parent().unwrap()).unwrap();
        let worker_branch = format!("sakti/w/{mid}/{attempt}");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-qb",
                &worker_branch,
                worker.to_str().unwrap(),
                &tip,
            ],
        );
        attempts.push((
            pid.to_owned(),
            base.to_owned(),
            tip,
            slice,
            attempt,
            worker_branch,
            worker,
        ));
    }
    sqlx::query("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)")
        .bind(&bid)
        .bind(id())
        .bind(json!({"slices":slices}).to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    for (pid, base, tip, slice, attempt, branch, worker) in attempts {
        let path = worker.to_str().unwrap();
        let directory = stamp(&worker);
        sqlx::query("INSERT INTO slice_attempts VALUES(?,?,?,?,?,?,?,?,'prepared',NULL)")
            .bind(&bid)
            .bind(&slice)
            .bind(&pid)
            .bind(&attempt)
            .bind(&base)
            .bind(&branch)
            .bind(path)
            .bind(&directory)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,?,'completed',1,'full_access',NULL)")
            .bind(&attempt)
            .bind(&bid)
            .bind(&slice)
            .bind(&pid)
            .bind(&base)
            .bind(&branch)
            .bind(path)
            .bind(&directory)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)")
            .bind(&bid)
            .bind(&slice)
            .bind(&pid)
            .bind(&attempt)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
            .bind(&attempt)
            .bind(&tip)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,?,?,?,?,?)")
            .bind(&bid)
            .bind(&slice)
            .bind(&pid)
            .bind(&attempt)
            .bind(&base)
            .bind(&tip)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    pool.close().await;
    tag(&case, stop);
    let h = Host::start(&case).await;
    h.post(
        &format!("{MISSION}/resume-all"),
        &json!({"request_id":id()}),
        202,
    )
    .await;
    (case, h)
}
async fn item(h: &Host, state: &str) -> Value {
    h.poll(LIST, |v| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["scope"] == "verify" && r["state"] == state)
    })
    .await["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["scope"] == "verify")
        .unwrap()
        .clone()
}
#[tokio::test]
async fn unoffered_same_candidate_resumes_once_and_reaches_only_in_review() {
    let (c, h) = fixture("before-offer").await;
    let t = item(&h, "resumable").await;
    assert_eq!(prompts(&c), 0);
    let body = req(&t);
    h.stop().await;
    fs::remove_file(c.0.join("before-offer")).unwrap();
    let h = Host::start(&c).await;
    assert_eq!(item(&h, "resumable").await["attempt_id"], t["attempt_id"]);
    let (a, b) = tokio::join!(h.post(POST, &body, 200), h.post(POST, &body, 200));
    assert_eq!(a, b);
    assert_eq!(a["results"][0]["outcome"], "resumed");
    let done = h
        .poll(&format!("{MISSION}/verify"), |s| s["state"] == "passed")
        .await;
    assert_eq!(done["review"]["review_id"], t["mission_id"]);
    assert_eq!(done["prior_attempts"][0]["run_id"], t["attempt_id"]);
    assert_eq!(done["run_id"], t["attempt_id"]);
    assert_eq!(prompts(&c), 1);
    h.stop().await;
    let h = Host::start(&c).await;
    assert_eq!(h.post(POST, &body, 200).await, a);
    assert_eq!(
        h.post(POST, &req(&t), 200).await["results"][0]["outcome"],
        "stale"
    );
    let pool = db(&c).await;
    let phase: String = sqlx::query_scalar("SELECT phase FROM lifecycle_state")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(phase, "in_review");
    assert_eq!(prompts(&c), 1);
    h.stop().await;
}
#[tokio::test]
async fn moved_candidate_and_post_offer_effects_are_never_reoffered() {
    let (c, h) = fixture("before-offer").await;
    let t = item(&h, "resumable").await;
    git(
        &c.0.join("API"),
        &["commit", "--allow-empty", "-qm", "target changed"],
    );
    assert_eq!(
        h.post(POST, &req(&t), 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(prompts(&c), 0);
    h.stop().await;
    let (c, h) = fixture("after-offer").await;
    let t = item(&h, "blocked").await;
    assert_eq!(prompts(&c), 1);
    let body = req(&t);
    assert_eq!(
        h.post(POST, &body, 200).await["results"][0]["outcome"],
        "blocked"
    );
    h.post(
        &format!("{MISSION}/verify/retry"),
        &json!({"review_id":t["mission_id"],"request_id":id()}),
        409,
    )
    .await;
    assert_eq!(prompts(&c), 1);
    h.stop().await;
}

#[tokio::test]
async fn a_recovered_question_loads_the_proven_completed_boundary() {
    let (c, h) = fixture("queue-question").await;
    support::until(
        || c.0.join("reached-question").exists(),
        "initial Verify offer",
    )
    .await;
    let view = h.get(&format!("{MISSION}/verify")).await;
    let rid = view["review"]["review_id"].as_str().unwrap();
    let root = view["run_id"].as_str().unwrap();
    let chat = format!("{MISSION}/verify/reviews/{rid}/runs/{root}/chat");
    h.post(
        &format!("{chat}/messages"),
        &json!({"request_id":id(),"text":"Does the pinned source change?"}),
        202,
    )
    .await;
    tag(&c, "before-offer");
    fs::remove_file(c.0.join("queue-question")).unwrap();
    let t = item(&h, "resumable").await;
    assert_eq!(t["mission_id"], rid);
    assert_ne!(t["attempt_id"], root);
    assert_eq!(prompts(&c), 1);
    fs::remove_file(c.0.join("before-offer")).unwrap();
    h.post(
        &format!("{MISSION}/verify/retry"),
        &json!({"review_id":rid,"request_id":id()}),
        202,
    )
    .await;
    let v = h
        .poll(&format!("{MISSION}/verify"), |s| {
            s["state"] == "passed" && s["prior_attempts"].is_array()
        })
        .await;
    assert_eq!(v["run_id"], root);
    let row = h.get(&chat).await;
    assert_eq!(row["messages"][0]["status"], "completed");
    let log = fs::read_to_string(c.0.join("verify-wire.jsonl")).unwrap();
    let wire: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(wire.len(), 2);
    assert_eq!(wire[1]["restored"], true);
    assert_eq!(wire[1]["id"], wire[0]["id"]);
    assert_eq!(wire[1]["cwd"], wire[0]["cwd"]);
    assert!(
        wire[1]["message"]
            .as_str()
            .unwrap()
            .contains("Does the pinned source change?")
    );
    h.stop().await;
}

#[tokio::test]
async fn cancelled_and_superseded_journals_never_admit_a_new_review() {
    let (c, h) = fixture("before-offer").await;
    let target = item(&h, "resumable").await;
    let pool = db(&c).await;
    let old = target["attempt_id"].as_str().unwrap();
    // The cancellation is durable before the POST, even if an older GET saw
    // an unoffered witness. The Host must re-read both under its write lock.
    sqlx::query("UPDATE verify_runs SET error_code='cancelled' WHERE run_id=?")
        .bind(old)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        h.post(POST, &req(&target), 200).await["results"][0]["outcome"],
        "blocked"
    );
    assert_eq!(prompts(&c), 0);
    // A changed revision or superseding lifecycle gate no longer owns this review.
    sqlx::query("UPDATE mission_delivery_gate SET spec_revision=spec_revision+1")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        h.post(POST, &req(&target), 200).await["results"][0]["outcome"],
        "blocked"
    );
    // Neither an obsolete review nor a guessed target can authorize a successor.
    sqlx::query(
        "UPDATE lifecycle_state SET phase='build',review_id=NULL,resume_required=1,version=version+1",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        h.post(POST, &req(&target), 200).await["results"][0]["outcome"],
        "stale"
    );
    assert_eq!(prompts(&c), 0);
    let successors: i64 = sqlx::query_scalar("SELECT count(*) FROM verify_native_successors")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(successors, 0);
    h.stop().await;
}
