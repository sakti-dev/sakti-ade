//! The HTTP edge, actual Verify pump, pinned evidence lease and scripted
//! runtime share one SQLite journal. Barriers, not sleeps, order each race.
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use reylo::sqlx;
use sakti_runtime_contract::{
    DispatchState, RunCompletion, RunErrorCode, RunEvent, RunFailure, RunPort, RunPurpose,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

use super::super::{STALE, chat as inbox, git as pins, store};
use super::{Ports, Service, fixtures::*, http};
use crate::builds::reference_delivery::fixtures as references;
use crate::lifecycle_contract::ReviewVerdict;

fn path(review: &str, run: &str) -> String {
    format!("/reviews/{review}/runs/{run}/chat")
}

fn body(text: &str) -> Value {
    json!({"request_id":id(),"text":text})
}

async fn get(s: &Service, url: &str) -> Value {
    http(s, url, Value::Null, 200).await
}

async fn post(s: &Service, url: &str, request: &Value, status: u16) -> Value {
    http(s, &format!("{url}/messages"), request.clone(), status).await
}

async fn current(s: &Service) -> String {
    let v = get(s, "").await;
    path(
        v["review"]["review_id"].as_str().unwrap(),
        v["run_id"].as_str().unwrap(),
    )
}

async fn queue(f: &Fixture, s: &Service) -> String {
    let snapshot = s
        .read(async |db| store::load_sqlx(db, M).await)
        .await
        .unwrap()
        .unwrap();
    let (_keep, stop) = watch::channel(false);
    let input = pins::inspect(&f.root, &snapshot, &stop).await.unwrap();
    s.write(async move |db| store::queue_sqlx(db, &snapshot, Ok(input)).await)
        .await
        .unwrap();
    current(s).await
}

fn start(s: &Service) -> tokio::task::JoinHandle<()> {
    let service = s.clone();
    tokio::spawn(async move { tick(&service).await })
}

async fn entered(notify: &Notify) {
    tokio::time::timeout(Duration::from_secs(30), notify.notified())
        .await
        .unwrap();
}

fn pending(f: &Fixture) {
    assert_eq!(f.phase(), "verify");
    assert_eq!(
        f.get(
            "SELECT CAST(count(*) AS TEXT) FROM lifecycle_reviews WHERE verdict_json IS NOT NULL"
        ),
        "0"
    );
}

#[tokio::test]
async fn accept_during_review_and_during_follow_up_fences_pass_and_survives_restart() {
    const FIRST: &str = "  also check an expired token 👋\r\n";
    const SECOND: &str = "Check an empty list too.\n";
    let f = Fixture::new();
    f.sql(references::SCHEMA);
    let mut db = f.db().await;
    references::insert_sqlx(
        &mut db,
        M,
        0,
        json!({"id":"criteria","purpose":"context","audience_project_ids":[],
               "source":{"kind":"mission","name":"criteria.md"}}),
        "Frozen approval context",
    )
    .await;
    drop(db);
    f.sql(include_str!(
        "../../../../tests/fixtures/schema/agent-roles.sql"
    ));
    let selection = json!({"configuration":{"agent_id":"pi","model":"example/frozen",
                           "options":{"thinking":"low"}},"profile_id":null});
    sqlx::query("INSERT INTO agent_role_preferences VALUES('verify',?)")
        .bind(selection.to_string())
        .execute(&mut f.db().await)
        .await
        .unwrap();
    let tip = git(&f.tree(P), &["rev-parse", "HEAD"]);
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (arrive, wait) = (started.clone(), release.clone());
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let fallback: RunPort = Arc::new(|_, _, _| panic!("lost snapshot grant"));
    let ports = Ports::managed(f.root.clone(), fallback).with_snapshot_read(Arc::new(
        move |attempt, reviewer, read| {
            assert_eq!(serde_json::to_value(reviewer).unwrap(), selection);
            let n = calls.fetch_add(1, Ordering::SeqCst);
            let attempt = attempt.to_owned();
            let (arrive, wait, tip) = (arrive.clone(), wait.clone(), tip.clone());
            let harness: RunPort = Arc::new(move |request, output, _| {
                assert_eq!(request.purpose, RunPurpose::Verify);
                assert_eq!(request.attempt_id, attempt);
                assert!(request.history.is_empty());
                let (_, context) = request
                    .instructions
                    .split_once("\nHost context (JSON): ")
                    .unwrap();
                let context: Value = serde_json::from_str(context).unwrap();
                assert_eq!(context["input"]["build"]["build_id"], B);
                assert_eq!(context["input"]["projects"][0]["mission_commit"], tip);
                assert_eq!(context["evidence"][0]["mission_commit"], tip);
                assert_eq!(context["specification"]["revision"], 1);
                assert_eq!(context["references"][0]["text"], "Frozen approval context");
                match n {
                    0 => assert!(!request.instructions.contains(FIRST)),
                    1 => assert_eq!(request.prompt, FIRST),
                    2 => assert_eq!(request.prompt, SECOND),
                    _ => panic!("unexpected replay"),
                }
                let (arrive, wait, tip) = (arrive.clone(), wait.clone(), tip.clone());
                let read = read.clone();
                Box::pin(async move {
                    if n < 2 {
                        arrive.notify_one();
                        wait.notified().await;
                    }
                    // A concurrent POST must not revoke an in-flight grant.
                    let evidence = read(P.into(), "tracked".into()).await.unwrap();
                    assert!(evidence.contains(&tip));
                    let reply = json!({"verdict":"passed","summary":format!("Checked {n}")});
                    output
                        .send(RunEvent::TextDelta(reply.to_string()))
                        .await
                        .unwrap();
                    Ok(RunCompletion {
                        provider_session_id: None,
                    })
                })
            });
            harness
        },
    ));
    let s = f.open(ports).await;
    let task = start(&s);
    entered(&started).await;
    let url = current(&s).await;
    let first = body(FIRST);
    let saved = post(&s, &url, &first, 202).await;
    assert_eq!(
        saved,
        json!({
            "sequence":1,"request_id":first["request_id"],"text":FIRST,
            "status":"queued","reply_text":"","error_code":null
        })
    );
    assert_eq!(post(&s, &url, &first, 200).await, saved);
    f.sql("DELETE FROM agent_role_preferences");
    release.notify_one();
    task.await.unwrap();
    pending(&f);
    assert_eq!(current(&s).await, url);
    let task = start(&s);
    entered(&started).await;
    let page = get(&s, &url).await;
    assert_eq!(page["build_id"], B);
    assert_eq!(page["mission_id"], M);
    assert_eq!(page["can_send"], true);
    assert_eq!(page["messages"][0]["status"], "running");
    let second = body(SECOND);
    assert_eq!(post(&s, &url, &second, 202).await["sequence"], 2);
    tick(&s).await;
    assert_eq!(count.load(Ordering::SeqCst), 2);
    release.notify_one();
    task.await.unwrap();
    pending(&f);
    let page = get(&s, &format!("{url}?limit=1")).await;
    assert_eq!(page["next_cursor"], 1);
    assert_eq!(page["messages"][0]["status"], "completed");
    let page = get(&s, &format!("{url}?after_sequence=1&limit=101")).await;
    assert!(page["next_cursor"].is_null());
    assert_eq!(page["messages"][0]["text"], SECOND);
    tokio::join!(tick(&s), tick(&s));
    assert_eq!(f.phase(), "in_review");
    assert_eq!(count.load(Ordering::SeqCst), 3);
    assert_eq!(
        f.get("SELECT CAST(count(DISTINCT run_id) AS TEXT) FROM verify_chat_attempts"),
        "2"
    );
    let s = f.open(pass()).await;
    let after = get(&s, &url).await;
    assert_eq!(after["can_send"], false);
    assert_eq!(after["messages"][1]["status"], "completed");
    let reply: Value =
        serde_json::from_str(after["messages"][0]["reply_text"].as_str().unwrap()).unwrap();
    assert_eq!(reply["summary"], "Checked 1");
    assert_eq!(post(&s, &url, &first, 200).await, after["messages"][0]);
    let mut conflict = first.clone();
    conflict["text"] = json!(FIRST.trim());
    assert_eq!(
        post(&s, &url, &conflict, 409).await["code"],
        "idempotency_conflict"
    );
    assert_eq!(
        post(&s, &url, &body("late"), 409).await["code"],
        "stale_state"
    );
    assert_eq!(f.phase(), "in_review");
}

#[tokio::test]
async fn wrong_targets_limits_and_moved_pins_fail_before_dispatch() {
    let f = Fixture::new();
    let s = f.open(pass()).await;
    let url = queue(&f, &s).await;
    let rid = f.get("SELECT review_id FROM lifecycle_state");
    let run = f.get("SELECT run_id FROM verify_runs");
    for bogus in [path(&rid, &id()), path(&id(), &run)] {
        http(&s, &bogus, Value::Null, 404).await;
        post(&s, &bogus, &body("not yours"), 404).await;
    }
    post(&s, &path(&rid, "bad"), &body("malformed"), 400).await;
    for invalid in [
        body("  \t\n"),
        json!({"request_id":"not-a-uuid","text":"x"}),
        json!({"request_id":id(),"text":"x","review_id":rid}),
    ] {
        post(&s, &url, &invalid, 400).await;
    }
    for query in ["limit=0", "after_sequence=-1", "limit=1&limit=2", "extra=3"] {
        http(&s, &format!("{url}?{query}"), Value::Null, 400).await;
    }
    post(&s, &url, &body(&"é".repeat(4097)), 413).await;
    let max = body(&"é".repeat(4096));
    post(&s, &url, &max, 202).await;
    assert_eq!(
        get(&s, &format!("{url}?after_sequence={}", u64::MAX)).await["messages"],
        json!([])
    );
    post(&s, &path(&rid, &id()), &max, 409).await;
    git(&f.repo(Q), &["commit", "--allow-empty", "-qm", "move"]);
    assert_eq!(get(&s, &url).await["can_send"], false);
    post(&s, &url, &body("wrong commit"), 409).await;
    tick(&s).await;
    assert_eq!(f.phase(), "build");
    assert_eq!(post(&s, &url, &max, 200).await["status"], "interrupted");
}

#[tokio::test]
async fn failed_primary_then_invalid_supplement_requires_retry_and_keeps_attempt_affinity() {
    let f = Fixture::new();
    let mut ports = pass();
    let good = ports.review;
    let calls = AtomicUsize::new(0);
    ports.review = Arc::new(
        move |req, tx, stop| match calls.fetch_add(1, Ordering::SeqCst) {
            0 => Box::pin(async {
                Err(RunFailure {
                    code: RunErrorCode::Timeout,
                    dispatch: DispatchState::Dispatched,
                })
            }),
            1 => {
                assert!(req.follow_up.is_none());
                good(req, tx, stop)
            }
            2 => {
                assert_eq!(req.follow_up.as_deref(), Some("don't skip"));
                Box::pin(async move {
                    tx.send(RunEvent::TextDelta("looks good".into()))
                        .await
                        .unwrap();
                    Ok(ReviewVerdict::Passed {
                        summary: "pretend".into(),
                    })
                })
            }
            3 => {
                assert_eq!(req.follow_up.as_deref(), Some("don't skip"));
                good(req, tx, stop)
            }
            _ => panic!("unrequested dispatch"),
        },
    );
    let s = f.open(ports).await;
    let old = queue(&f, &s).await;
    let rid = f.get("SELECT review_id FROM lifecycle_state");
    let req = body("don't skip");
    post(&s, &old, &req, 202).await;
    tick(&s).await;
    pending(&f);
    let retry = json!({"request_id":id(),"review_id":rid});
    http(&s, "/retry", retry, 202).await;
    let new = current(&s).await;
    assert_ne!(new, old);
    post(&s, &old, &body("obsolete"), 409).await;
    tick(&s).await;
    pending(&f);
    tick(&s).await;
    pending(&f);
    let bad = post(&s, &old, &req, 200).await;
    assert_eq!(bad["status"], "failed");
    assert_eq!(bad["error_code"], "invalid_response");
    assert_eq!(bad["reply_text"], "looks good");
    tick(&s).await;
    pending(&f);
    let retry = json!({"request_id":id(),"review_id":rid});
    http(&s, "/retry", retry.clone(), 202).await;
    http(&s, "/retry", retry, 200).await;
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
    assert_eq!(post(&s, &old, &req, 200).await["status"], "completed");
    assert_eq!(get(&s, &new).await["messages"], json!([]));
}

#[tokio::test]
async fn uncertain_supplement_keeps_partial_and_never_replays_without_explicit_resume() {
    let f = Fixture::new();
    let mut ports = pass();
    let good = ports.review;
    ports.review = Arc::new(move |req, tx, stop| {
        if req.follow_up.is_none() {
            return good(req, tx, stop);
        }
        Box::pin(async move {
            tx.send(RunEvent::TextDelta("partial response".into()))
                .await
                .unwrap();
            std::future::pending().await
        })
    });
    let s = f.open(ports).await;
    let url = queue(&f, &s).await;
    let req = body("also inspect expiry");
    post(&s, &url, &req, 202).await;
    tick(&s).await;
    let task = start(&s);
    tokio::time::timeout(Duration::from_secs(30), async {
        let persisted = "SELECT CAST(count(*) AS TEXT) FROM verify_runs
                         WHERE partial_text='partial response'";
        while f.get(persisted) == "0" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    task.abort();
    let _ = task.await;
    f.sql("UPDATE lifecycle_state SET resume_required=1,version=version+1");
    let mut ports = pass();
    let good = ports.review;
    ports.review = Arc::new(move |req, tx, stop| {
        assert_eq!(req.follow_up.as_deref(), Some("also inspect expiry"));
        good(req, tx, stop)
    });
    let s = f.open(ports).await;
    tick(&s).await;
    let saved = post(&s, &url, &req, 200).await;
    assert_eq!(saved["status"], "interrupted");
    assert_eq!(saved["error_code"], "host_interrupted");
    assert_eq!(saved["reply_text"], "partial response");
    post(&s, &url, &body("parked"), 409).await;
    let request = id();
    s.resume(M, &request).await.unwrap();
    s.resume(M, &request).await.unwrap();
    tick(&s).await;
    pending(&f);
    assert_eq!(get(&s, &url).await["can_send"], false);
    f.sql("UPDATE lifecycle_state SET resume_required=0,version=version+1");
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
    assert_eq!(
        f.get(
            "SELECT dispatch FROM verify_runs WHERE state='interrupted'
             AND partial_text='partial response'"
        ),
        "dispatched"
    );
    assert_eq!(
        f.get("SELECT CAST(count(*) AS TEXT) FROM verify_chat_attempts"),
        "2"
    );
}

#[tokio::test]
async fn findings_win_in_either_order_and_repair_run_never_owns_chat() {
    for original in [true, false] {
        let f = Fixture::new();
        let mut ports = pass();
        let pass = ports.review;
        let fail = scripted(cases()["fail"].clone(), cases()["rework"].clone()).review;
        ports.review = Arc::new(move |req, tx, stop| {
            if req.follow_up.is_none() == original {
                fail(req, tx, stop)
            } else {
                pass(req, tx, stop)
            }
        });
        let s = f.open(ports).await;
        let url = queue(&f, &s).await;
        let req = body("check empty response");
        post(&s, &url, &req, 202).await;
        tick(&s).await;
        pending(&f);
        tick(&s).await;
        assert_eq!(get(&s, "").await["verdict"], cases()["fail"]);
        assert_eq!(f.phase(), "build");
        let leader = path(
            &f.get("SELECT review_id FROM lifecycle_state"),
            &f.get("SELECT run_id FROM verify_runs WHERE kind='leader'"),
        );
        post(&s, &leader, &body("must not reach Leader"), 409).await;
        assert_eq!(post(&s, &url, &req, 200).await["status"], "completed");
        tick(&s).await;
        assert_eq!(
            f.get("SELECT CAST(round AS TEXT) FROM lifecycle_state"),
            "2"
        );
    }
}

#[tokio::test]
async fn replacement_owns_publication_even_if_old_supplement_returns_pass() {
    let f = Fixture::new();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (arrive, wait) = (started.clone(), release.clone());
    let mut ports = pass();
    let good = ports.review;
    ports.review = Arc::new(move |req, tx, stop| {
        let pause = req.follow_up.is_some();
        let ready = good(req, tx, stop);
        let (arrive, wait) = (arrive.clone(), wait.clone());
        Box::pin(async move {
            if pause {
                arrive.notify_one();
                wait.notified().await;
            }
            ready.await
        })
    });
    let s = f.open(ports).await;
    let old = queue(&f, &s).await;
    let req = body("old pins only");
    post(&s, &old, &req, 202).await;
    tick(&s).await;
    let task = start(&s);
    entered(&started).await;
    f.sql("UPDATE lifecycle_state SET phase='build',review_id=NULL,version=version+1");
    git(&f.repo(P), &["commit", "--allow-empty", "-qm", "next"]);
    let new = queue(&f, &s).await;
    assert_ne!(old, new);
    release.notify_one();
    task.await.unwrap();
    pending(&f);
    assert_eq!(current(&s).await, new);
    post(&s, &old, &body("too late"), 409).await;
    assert_eq!(post(&s, &old, &req, 200).await["status"], "interrupted");
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
    assert_eq!(
        f.get("SELECT CAST(count(*) AS TEXT) FROM lifecycle_reviews WHERE verdict_json IS NULL"),
        "1"
    );
}

#[tokio::test]
async fn restoring_the_same_seal_does_not_replay_a_failed_follow_up() {
    let f = Fixture::new();
    let mut ports = pass();
    let good = ports.review;
    let tree = f.tree(P);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    ports.review = Arc::new(move |req, tx, stop| {
        if req.follow_up.is_some() && seen.fetch_add(1, Ordering::SeqCst) == 0 {
            std::fs::write(tree.join("unexpected"), "changed during dispatch").unwrap();
        }
        good(req, tx, stop)
    });
    let s = f.open(ports).await;
    let url = queue(&f, &s).await;
    let rid = f.get("SELECT review_id FROM lifecycle_state");
    let req = body("check this pin");
    post(&s, &url, &req, 202).await;
    tick(&s).await;
    tick(&s).await;
    assert_eq!(f.phase(), "build");
    std::fs::remove_file(f.tree(P).join("unexpected")).unwrap();
    tick(&s).await;
    tick(&s).await;
    pending(&f);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(post(&s, &url, &req, 200).await["status"], "failed");
    let retry = json!({"review_id":rid,"request_id":id()});
    http(&s, "/retry", retry, 202).await;
    tick(&s).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(f.phase(), "in_review");
}

#[tokio::test]
#[ignore = "requires the Linux Bubblewrap and Nix verification sandbox"]
async fn follow_up_reuses_the_single_approved_check_receipt() {
    approved_check_follow_up(false).await;
}

#[tokio::test]
#[ignore = "requires the Linux Bubblewrap and Nix verification sandbox"]
async fn follow_up_reuses_the_reviewed_worktree_check_receipt() {
    approved_check_follow_up(true).await;
}

async fn approved_check_follow_up(reviewed: bool) {
    let script = "grep -qx 'integrated api' tracked\n";
    let f = Fixture::with_projects(false, |_, root| {
        std::fs::write(
            root.join("verify.sh"),
            if reviewed { "exit 19\n" } else { script },
        )
        .unwrap();
        git(root, &["add", "verify.sh"]);
    });
    super::approve_check(&f, "verify.sh").await;
    let digest = if reviewed {
        let digest = crate::builds::git::check_digest(script.as_bytes());
        let mut db = f.db().await;
        sqlx::raw_sql(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/reylo/migrations/20261225090001_specify_verification_check_snapshots.sql"
        )))
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query("UPDATE specify_revisions SET content=json_set(content,'$.verification_check.source','mission_worktree') WHERE mission_id=?")
            .bind(M).execute(&mut db).await.unwrap();
        sqlx::query(
            "UPDATE build_authorizations SET
             specification=json_set(specification,'$.content.verification_check.source','mission_worktree'),
             verification_check_sha256=? WHERE build_id=?",
        ).bind(&digest).bind(B).execute(&mut db).await.unwrap();
        sqlx::query(
            "INSERT INTO specify_verification_check_snapshots(mission_id,revision,project_id,path,sha256,content)
             VALUES(?,1,?,'verify.sh',?,?)",
        ).bind(M).bind(P).bind(&digest).bind(script.as_bytes()).execute(&mut db).await.unwrap();
        Some(digest)
    } else {
        None
    };
    let mut ports = pass();
    let good = ports.review;
    let tip = git(&f.tree(P), &["rev-parse", "HEAD"]);
    ports.review = Arc::new(move |req, tx, stop| {
        let context = serde_json::to_value(&req).unwrap();
        assert_eq!(context["check_receipt"]["checked_commit"], tip);
        assert_eq!(context["check_receipt"]["exit_code"], 0);
        good(req, tx, stop)
    });
    let s = f.open(ports).await;
    let url = queue(&f, &s).await;
    post(&s, &url, &body("check candidate"), 202).await;
    tick(&s).await;
    pending(&f);
    let receipt = get(&s, "").await["check_receipt"].clone();
    assert_eq!(receipt["script"], "verify.sh");
    assert_eq!(receipt["script_sha256"].as_str(), digest.as_deref());
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
    assert_eq!(get(&s, "").await["check_receipt"], receipt);
    assert_eq!(
        f.get("SELECT CAST(count(*) AS TEXT) FROM verify_check_receipts"),
        "1"
    );
}

#[tokio::test]
async fn publication_between_inspection_and_admission_rejects_the_delayed_write() {
    let f = Fixture::new();
    let s = f.open(pass()).await;
    let url = queue(&f, &s).await;
    // Hold the exact snapshot a POST had inspected before its final write.
    let before = s.snapshot(M).await.unwrap().unwrap();
    let (_keep, stop) = watch::channel(false);
    let checked = pins::inspect(&f.root, &before, &stop).await.unwrap();
    assert!(before.matches(&checked));
    let target: inbox::Target = serde_json::from_value(json!({
        "id":M,"review_id":checked.input.review_id,
        "run_id":before.run.as_ref().unwrap().id
    }))
    .unwrap();
    let message: inbox::SendMessage = serde_json::from_value(body("lost race")).unwrap();
    tick(&s).await;
    assert_eq!(f.phase(), "in_review");
    let delayed = s
        .write(async move |db| target.accept_sqlx(db, &message, Some(&before)).await)
        .await;
    assert!(matches!(delayed, Err(STALE)));
    assert_eq!(get(&s, &url).await["messages"], json!([]));
}

/// Start at the durable claim boundary. The journal intentionally contains no
/// runnable script in this fixture: executing it again instead of using the
/// confirmed receipt would fail. The sandboxed check itself is covered above.
#[tokio::test]
async fn a_claimed_successor_reuses_only_the_exact_prior_check() {
    for drift in [false, true] {
        let f = Fixture::with_projects(false, |_, _| {});
        super::approve_check(&f, "verify.sh").await;
        let service = f.open(pass()).await;
        queue(&f, &service).await;
        let mut db = f.db().await;
        let (first, rid, seal): (String, String, String) = sqlx::query_as(
            "SELECT run_id,review_id,seal FROM verify_runs JOIN verify_inputs USING(review_id)",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        let checked = git(&f.tree(P), &["rev-parse", "HEAD"]);
        let base = git(&f.repo(P), &["rev-parse", "HEAD"]);
        let receipt = json!({"project_id": P, "script":"verify.sh", "script_commit":base,
            "checked_commit":if drift { &base } else { &checked }, "exit_code":0});
        sqlx::query("UPDATE verify_runs SET state='failed',error_code='policy_unsupported',dispatch='not_dispatched' WHERE run_id=?")
            .bind(&first)
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO verify_native_attempts(run_id,review_id,seal,selection,position,check_json,prompt_revision)
             VALUES(?,?,?,'{}','{}',?,?)",
        )
        .bind(&first)
        .bind(&rid)
        .bind(&seal)
        .bind(receipt.to_string())
        .bind("0".repeat(64))
        .execute(&mut db)
        .await
        .unwrap();
        let next = store::enqueue_sqlx(&mut db, &rid, false, None, None)
            .await
            .unwrap();
        sqlx::query("INSERT INTO verify_native_successors VALUES(?,?,?)")
            .bind(&first)
            .bind(&next)
            .bind(&first)
            .execute(&mut db)
            .await
            .unwrap();
        drop(db);
        tick(&service).await;
        let view = get(&service, "").await;
        assert_eq!(view["run_id"], first);
        assert_eq!(view["prior_attempts"][0]["successor"], next);
        if drift {
            assert_eq!(view["error_code"], "verification_check_unavailable");
            assert!(view["verdict"].is_null());
            assert_eq!(f.phase(), "verify");
        } else {
            assert_eq!(view["check_receipt"], receipt);
            assert_eq!(f.phase(), "in_review");
        }
    }
}
