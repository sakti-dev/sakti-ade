//! Service tests run independently of Host composition and neighboring lifecycle owners.
#[allow(dead_code, unused_imports)]
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[allow(dead_code)]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/verify/mod.rs"]
mod mission_verify;
mod mission_verify_fixtures;

use std::{fs, sync::Arc, time::Duration};

use lifecycle_contract::{ReviewInput, ReviewVerdict};
use mission_verify::{Ports, Service, router};
use mission_verify_fixtures::*;
use rusqlite::params;
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunEvent, RunFailure};
use serde_json::{Value, json};
use tokio::sync::watch;

async fn http(s: &Service, suffix: &str, payload: Value, expected: u16) -> Value {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/v1/missions/{M}/verify{suffix}",
        listener.local_addr().unwrap()
    );
    let app = router(s.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = if suffix.is_empty() {
        client.get(url)
    } else {
        client
            .post(url)
            .header("content-type", "application/json")
            .body(payload.to_string())
    };
    let response = request.send().await.unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let status = response.status().as_u16();
    let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    server.abort();
    assert_eq!(status, expected, "{body}");
    body
}

#[tokio::test]
async fn restart_gap_cleanliness_complete_receipts_concurrent_claim_and_real_acp() {
    let f = Fixture::new();
    f.sql("UPDATE lifecycle_state SET resume_required=1,version=version+1");
    let s = f.open(Ports::managed(f.root.clone(), peer()));
    let resume = id();
    s.resume(M, &resume).await.unwrap();
    tick(&s).await;
    assert_eq!(http(&s, "", Value::Null, 200).await["state"], "waiting");
    f.sql("UPDATE lifecycle_state SET resume_required=0,version=version+1");
    let tree = f.tree(Q);
    fs::write(tree.join("loose"), "manual").unwrap();
    tick(&s).await;
    assert_eq!(
        http(&s, "", Value::Null, 200).await["blocking_project_id"],
        Q
    );
    git(&tree, &["add", "loose"]);
    tick(&s).await;
    assert_eq!(f.phase(), "build");
    git(&tree, &["restore", "--staged", "loose"]);
    fs::remove_file(tree.join("loose")).unwrap();
    fs::write(tree.join("tracked"), "dirty").unwrap();
    tick(&s).await;
    assert_eq!(f.phase(), "build");
    git(&tree, &["restore", "tracked"]);
    f.sql(
        "CREATE TABLE save AS SELECT * FROM lifecycle_integrations;
           DELETE FROM lifecycle_integrations WHERE slice_id='api'",
    );
    tick(&s).await;
    assert_eq!(f.phase(), "build");
    f.sql("INSERT OR IGNORE INTO lifecycle_integrations SELECT * FROM save");
    tokio::join!(tick(&s), tick(&s));
    assert_eq!(f.phase(), "in_review");
    tick(&s).await;
    let response = http(&s, "", Value::Null, 200).await;
    assert_eq!(response["state"], "passed");
    assert_eq!(response["review"]["projects"][0]["project_id"], P);
    assert_eq!(response["review"]["projects"][1]["project_id"], Q);
    assert_eq!(f.get("SELECT CAST(count(*) AS TEXT) FROM verify_runs"), "1");
    assert!(!response.to_string().contains(f.root.to_str().unwrap()));
}

#[tokio::test]
async fn moved_target_changed_spec_or_manual_commit_cannot_pass() {
    for choice in 0..3 {
        let f = Fixture::new();
        let source = f.repo(Q);
        let tree = f.tree(P);
        let db = f.root.join("host.sqlite3");
        let mut ports = pass();
        let run = ports.review;
        ports.review = Arc::new(move |req, tx, stop| {
            match choice {
                0 => {
                    git(&source, &["commit", "--allow-empty", "-qm", "move"]);
                }
                1 => {
                    git(&tree, &["commit", "--allow-empty", "-qm", "manual"]);
                }
                _ => {
                    rusqlite::Connection::open(&db)
                        .unwrap()
                        .execute("UPDATE mission_delivery_gate SET spec_revision=2", [])
                        .unwrap();
                }
            }
            run(req, tx, stop)
        });
        let s = f.open(ports);
        tick(&s).await;
        assert_eq!(f.phase(), "build");
        assert_eq!(
            f.get("SELECT coalesce(verdict_json,'unset') FROM lifecycle_reviews"),
            "unset"
        );
        assert!(
            !http(&s, "", Value::Null, 200).await["partial_text"]
                .as_str()
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn findings_graph_loop_repeat_block_and_exact_human_direction() {
    let f = Fixture::new();
    let cases = cases();
    let s = f.open(scripted(cases["fail"].clone(), cases["rework"].clone()));
    tick(&s).await;
    assert_eq!(f.phase(), "build");
    tick(&s).await;
    assert_eq!(
        f.get("SELECT CAST(round AS TEXT) FROM lifecycle_state"),
        "2"
    );
    tick(&s).await;
    assert_eq!(
        f.get("SELECT CAST(count(*) AS TEXT) FROM lifecycle_reviews"),
        "1"
    );
    f.integrate(P, "api-empty-response-fix");
    let mut graph = cases["rework"].clone();
    graph[0]["id"] = json!("different-id");
    let s = f.open(scripted(cases["fail"].clone(), graph.clone()));
    tick(&s).await;
    tick(&s).await;
    assert_eq!(
        f.get("SELECT blocker FROM lifecycle_state"),
        "verify_no_progress"
    );
    let review = f.get("SELECT review_id FROM lifecycle_state");
    let request = id();
    let body =
        json!({"request_id":request,"review_id":review,"direction":"  try a fixture first\n"});
    let s = f.open(scripted(cases["pass"].clone(), graph));
    tick(&s).await;
    assert_eq!(
        http(&s, "/rework", body.clone(), 202).await,
        json!({"request_id":request})
    );
    tick(&s).await;
    http(&s, "/rework", body, 200).await;
    assert_eq!(
        f.get("SELECT direction FROM verify_runs WHERE direction IS NOT NULL LIMIT 1"),
        "  try a fixture first\n"
    );
    f.integrate(P, "different-id");
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
}

#[tokio::test]
async fn budget_survives_reopens_and_invalid_combined_graph_cannot_publish() {
    let f = Fixture::new();
    for n in 1..=4 {
        let mut graph = cases()["rework"].clone();
        graph[0]["id"] = json!(format!("fix-{n}"));
        graph[0]["objective"] = json!(format!("new approach {n}"));
        let s = f.open(scripted(cases()["fail"].clone(), graph));
        tick(&s).await;
        tick(&s).await;
        if n <= 3 {
            f.integrate(P, &format!("fix-{n}"));
        }
    }
    assert_eq!(
        f.get("SELECT blocker FROM lifecycle_state"),
        "verify_budget"
    );
    let s = f.open(pass());
    let review = f.get("SELECT review_id FROM lifecycle_state");
    http(
        &s,
        "/rework",
        json!({"request_id":id(),"review_id":review,"direction":"continue"}),
        202,
    )
    .await;
    tick(&s).await;
    assert_eq!(
        f.get("SELECT CAST(round AS TEXT) FROM lifecycle_state"),
        "5"
    );

    let f = Fixture::new();
    let mut graph = cases()["rework"].clone();
    graph[0]["depends_on"] = json!(["api-empty-response-fix"]);
    let s = f.open(scripted(cases()["fail"].clone(), graph));
    tick(&s).await;
    tick(&s).await;
    assert_eq!(
        f.get("SELECT CAST(count(*) AS TEXT) FROM lifecycle_rework"),
        "0"
    );
    assert_eq!(f.phase(), "build");
}

#[tokio::test]
async fn crash_partial_and_parked_resume_dispatch_once_preserving_every_pin() {
    let f = Fixture::new();
    let mut ports = pass();
    ports.review = Arc::new(|_, tx, _| {
        Box::pin(async move {
            tx.send(RunEvent::TextDelta("partial".into()))
                .await
                .unwrap();
            std::future::pending().await
        })
    });
    let s = f.open(ports);
    let task = tokio::spawn(async move { tick(&s).await });
    tokio::time::timeout(Duration::from_secs(30), async {
        while f.get("SELECT CAST(count(*) AS TEXT) FROM verify_runs WHERE partial_text='partial'")
            == "0"
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    let _ = task.await;
    f.sql("UPDATE lifecycle_state SET resume_required=1,version=version+1");
    let s = f.open(pass());
    let before = http(&s, "", Value::Null, 200).await;
    assert_eq!(before["partial_text"], "partial");
    assert_eq!(before["state"], "interrupted");
    let request = id();
    s.resume(M, &request).await.unwrap();
    s.resume(M, &request).await.unwrap();
    tick(&s).await;
    assert_eq!(f.phase(), "verify");
    f.sql("UPDATE lifecycle_state SET resume_required=0,version=version+1");
    tick(&s).await;
    s.resume(M, &request).await.unwrap();
    assert_eq!(f.phase(), "in_review");
    assert_eq!(
        http(&s, "", Value::Null, 200).await["review"],
        before["review"]
    );
    assert_eq!(
        f.get("SELECT CAST(count(DISTINCT run_id) AS TEXT) FROM verify_runs"),
        "2"
    );
    assert_eq!(
        f.get("SELECT partial_text FROM verify_runs ORDER BY seq LIMIT 1"),
        "partial"
    );
}

#[tokio::test]
async fn retry_is_idempotent_and_requires_valid_bounded_transcript_and_current_pins() {
    for code in [
        RunErrorCode::Timeout,
        RunErrorCode::Cancelled,
        RunErrorCode::AuthRequired,
    ] {
        let f = Fixture::new();
        let mut ports = pass();
        ports.review = Arc::new(move |_, _, _| {
            Box::pin(async move {
                Err(RunFailure {
                    code,
                    dispatch: DispatchState::Dispatched,
                })
            })
        });
        let s = f.open(ports);
        tick(&s).await;
        let review = f.get("SELECT review_id FROM lifecycle_state");
        let retry = json!({"review_id":review,"request_id":id()});
        http(
            &s,
            "/retry",
            json!({"review_id":id(),"request_id":id()}),
            404,
        )
        .await;
        http(&s, "/retry", retry.clone(), 202).await;
        http(&s, "/retry", retry.clone(), 200).await;
        let conflict = http(
            &s,
            "/retry",
            json!({"review_id":id(),"request_id":retry["request_id"]}),
            409,
        )
        .await;
        assert_eq!(conflict["code"], "idempotency_conflict");
        git(&f.repo(P), &["commit", "--allow-empty", "-qm", "move"]);
        tick(&s).await;
        assert_eq!(f.phase(), "build");
    }
    for output in [
        String::new(),
        "{".into(),
        "x".repeat(32769),
        cases()["fail"].to_string(),
    ] {
        let f = Fixture::new();
        let mut ports = pass();
        ports.review = Arc::new(move |_, tx, _| {
            let text = output.clone();
            Box::pin(async move {
                tx.send(RunEvent::TextDelta(text)).await.unwrap();
                Ok(ReviewVerdict::Passed {
                    summary: "pretend".into(),
                })
            })
        });
        let s = f.open(ports);
        tick(&s).await;
        assert_eq!(http(&s, "", Value::Null, 200).await["state"], "failed");
        assert_eq!(f.phase(), "verify");
    }
}

#[tokio::test]
async fn merge_guard_and_partial_repin_keep_proven_result() {
    let f = Fixture::new();
    let s = f.open(pass());
    tick(&s).await;
    let old: ReviewInput =
        serde_json::from_str(&f.get("SELECT input_json FROM lifecycle_reviews")).unwrap();
    f.sql("UPDATE lifecycle_state SET blocker='merge_active',version=version+1");
    http(
        &s,
        "/rework",
        json!({"request_id":id(),"review_id":old.review_id,"direction":"change"}),
        409,
    )
    .await;
    let tip = &old.projects[0].mission_commit;
    // Simulate immutable neighbor evidence without performing a merge.
    git(&f.repo(P), &["update-ref", "refs/heads/main", tip]);
    f.db()
        .execute(
            "INSERT INTO lifecycle_merged_projects VALUES(?,?,?,'refs/heads/main',?,?)",
            params![B, P, old.review_id, tip, tip],
        )
        .unwrap();
    git(&f.repo(Q), &["commit", "--allow-empty", "-qm", "advance"]);
    f.sql("UPDATE lifecycle_state SET phase='build',blocker=NULL,review_id=NULL,version=version+1");
    tick(&s).await;
    let new: ReviewInput = serde_json::from_str(
        &f.get("SELECT input_json FROM lifecycle_reviews ORDER BY rowid DESC LIMIT 1"),
    )
    .unwrap();
    assert_ne!(new.review_id, old.review_id);
    assert_eq!(new.projects[0].merged_commit.as_ref(), Some(tip));
    assert_ne!(new.projects[1].target_commit, old.projects[1].target_commit);
    assert_eq!(f.phase(), "in_review");
}

#[tokio::test]
async fn closed_stop_exits_without_claiming() {
    let f = Fixture::new();
    let s = f.open(pass());
    let (tx, stop) = watch::channel(false);
    drop(tx);
    s.run_pending(stop).await.unwrap();
    assert_eq!(f.phase(), "build");
}

#[tokio::test]
async fn clean_looking_operation_and_incomplete_binary_evidence_block_dispatch() {
    let f = Fixture::new();
    let s = f.open(pass());
    let tree = f.tree(P);
    let admin = std::path::PathBuf::from(git(&tree, &["rev-parse", "--absolute-git-dir"]));
    fs::write(admin.join("index.lock"), "").unwrap();
    tick(&s).await;
    assert_eq!(
        http(&s, "", Value::Null, 200).await["error_code"],
        "write_pending"
    );
    fs::remove_file(admin.join("index.lock")).unwrap();
    fs::write(tree.join("tracked"), [0, 1, 2]).unwrap();
    git(&tree, &["commit", "-qam", "binary"]);
    let tip = git(&tree, &["rev-parse", "HEAD"]);
    f.db()
        .execute(
            "UPDATE lifecycle_integrations SET mission_commit=? WHERE slice_id='api'",
            [&tip],
        )
        .unwrap();
    f.db()
        .execute(
            "UPDATE lifecycle_completed_attempts SET result_commit=? WHERE attempt_id IN
                   (SELECT attempt_id FROM lifecycle_integrations WHERE slice_id='api')",
            [&tip],
        )
        .unwrap();
    tick(&s).await;
    let response = http(&s, "", Value::Null, 200).await;
    assert_eq!(response["error_code"], "evidence_incomplete");
    assert_eq!(response["blocking_project_id"], P);
    assert!(response["review"].is_null());
}

#[tokio::test]
async fn unknown_project_cannot_authorize_and_manual_changes_require_exact_nonblank_direction() {
    let f = Fixture::new();
    let mut bad = cases()["fail"].clone();
    bad["findings"][0]["project_id"] = json!(id());
    let s = f.open(scripted(bad, cases()["rework"].clone()));
    tick(&s).await;
    let result = http(&s, "", Value::Null, 200).await;
    assert_eq!(result["state"], "failed");
    assert!(result["verdict"].is_null());
    let rid = result["review"]["review_id"].clone();
    let s = f.open(pass());
    http(
        &s,
        "/retry",
        json!({"request_id":id(),"review_id":rid}),
        202,
    )
    .await;
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
    for direction in ["  ".to_owned(), "é".repeat(4097)] {
        http(
            &s,
            "/rework",
            json!({"request_id":id(),"review_id":rid,"direction":direction}),
            400,
        )
        .await;
    }
    http(
        &s,
        "/rework",
        json!({"request_id":id(),"review_id":rid,"direction":"collect more evidence"}),
        202,
    )
    .await;
    assert_eq!(f.phase(), "build");
    tick(&s).await;
    assert_eq!(
        f.get("SELECT CAST(round AS TEXT) FROM lifecycle_state"),
        "2"
    );
}

#[tokio::test]
async fn supplemental_worker_is_exact_or_the_entire_response_is_discarded() {
    for worker in [
        json!(null),
        json!(["pi", null, {}]),
        json!({"agent_id":"Pi","model":null,"options":{}}),
        json!({"agent_id":"pi","options":{}}),
        json!({"agent_id":"pi","model":null,"options":{"mode":"full_access"}}),
        json!({"agent_id":"pi","model":" private","options":{}}),
        json!({"agent_id":"pi","model":null,"options":{},"profile_id":null}),
    ] {
        let f = Fixture::new();
        let mut graph = cases()["rework"].clone();
        let mut tail = graph[0].clone();
        tail["id"] = json!("more");
        tail["worker"] = worker;
        graph.as_array_mut().unwrap().push(tail);
        let s = f.open(scripted(cases()["fail"].clone(), graph));
        tick(&s).await;
        tick(&s).await;
        assert_eq!(
            f.get("SELECT CAST(round AS TEXT) FROM lifecycle_state"),
            "1"
        );
        assert_eq!(
            f.get("SELECT CAST(count(*) AS TEXT) FROM lifecycle_rework"),
            "0"
        );
        assert_eq!(
            f.get("SELECT state FROM verify_runs WHERE kind='leader'"),
            "failed"
        );
        assert_eq!(f.phase(), "build");
    }
    let f = Fixture::new();
    let mut graph = cases()["rework"].clone();
    graph[0]["worker"] = json!({"agent_id":"codex","model":"mini","options":{"reasoning":"low"}});
    let answer = graph.to_string();
    let s = f.open(Ports::managed(
        f.root.clone(),
        Arc::new(move |req, tx, _| {
            assert_eq!(req.selection.configuration.agent_id, "vibe");
            let text = if req.instructions.contains("frozen Mission Leader") {
                assert!(
                    req.instructions
                        .contains(lifecycle_contract::WORKER_INSTRUCTIONS)
                );
                answer.clone()
            } else {
                assert!(
                    !req.instructions
                        .contains(lifecycle_contract::WORKER_INSTRUCTIONS)
                );
                cases()["fail"].to_string()
            };
            Box::pin(async move {
                tx.send(RunEvent::TextDelta(text)).await.unwrap();
                Ok(sakti_runtime_contract::RunCompletion {
                    provider_session_id: None,
                })
            })
        }),
    ));
    tick(&s).await;
    tick(&s).await;
    let stored = f.get("SELECT graph_json FROM lifecycle_rework WHERE round=2");
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap(), graph);
    f.integrate(P, "api-empty-response-fix");
    tick(&f.open(pass())).await;
    assert_eq!(f.phase(), "in_review");
}
