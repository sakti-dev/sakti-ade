//! Standalone service acceptance: real pinned worktrees, Host tables and loopback routes.
#[allow(dead_code, unused_imports)]
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[allow(dead_code)]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[allow(dead_code)]
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/integration/mod.rs"]
mod worker_integration;
mod worker_integration_fixtures;

use builds::db;
use lifecycle_contract::RequestId;
use sakti_runtime_contract::{DispatchState, RunErrorCode, RunFailure};
use serde_json::json;
use std::{env, fs, path::PathBuf, sync::Arc, time::Duration};
use tokio::process::Command;
use uuid::Uuid;
use worker_integration as wi;
use worker_integration_fixtures::{Fixture, Http, Pump, git, wait};

#[tokio::test]
async fn exact_receipt_replay_and_zero_change() {
    for mode in ["fast", "noop", "already"] {
        let f = Fixture::new(mode);
        let s = f.open();
        let h = Http::new(&f, s.clone()).await;
        assert!(!f.ready());
        assert_eq!(h.read().await["integrations"][0]["state"], "pending");
        let p = Pump::start(s);
        wait(|| f.ready()).await;
        p.stop().await.unwrap();
        let mut expected = f.expected();
        if mode == "already" {
            expected
                .previous_mission_commit
                .clone_from(&expected.mission_commit);
        }
        assert_eq!(
            h.read().await,
            json!({ "integrations": [{
            "attempt": f.completed.key, "state": "integrated", "receipt": expected, "error_code": null
        }] })
        );
        assert_eq!(
            git(&f.worker, &["rev-parse", "HEAD"]),
            expected.mission_commit
        );
        // Last receipt committed, Verify not queued. Boot must leave the Mission parked.
        f.park();
        let s = f.open();
        let p = Pump::start(s.clone());
        let id = RequestId {
            request_id: Uuid::new_v4().to_string(),
        };
        for _ in 0..2 {
            s.resume(f.build.mission_id.clone(), id.clone())
                .await
                .unwrap();
        }
        assert_eq!(f.count("wi_resumes"), 1);
        assert_eq!(f.count("lifecycle_state WHERE resume_required=1"), 1);
        assert_eq!(f.count("lifecycle_reviews"), 0);
        p.stop().await.unwrap();
        assert_eq!(f.count("lifecycle_integrations"), 1);
    }
}

#[tokio::test]
async fn fixture_pump() {
    let Some(root) = env::var_os("WI_HOST_FIXTURE") else {
        return;
    };
    let root = PathBuf::from(root);
    let p = Pump::start(
        wi::open(
            root.join("data"),
            worker_integration_fixtures::recording(Default::default()),
        )
        .unwrap(),
    );
    wait(|| root.join("stop").exists()).await;
    p.stop().await.unwrap();
}

#[tokio::test]
async fn project_serialization_independent_progress_and_receipt_barrier() {
    let f = Fixture::new("parallel");
    let path = env::join_paths(
        std::iter::once(f.root.join("bin")).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "fixture_pump"])
        .env("WI_HOST_FIXTURE", &f.root)
        .env("PATH", path)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait(|| f.root.join("at-cas").exists()).await;
    wait(|| f.count("lifecycle_integrations WHERE slice_id='other'") == 1).await;
    assert_eq!(f.count("wi_operations WHERE state='applying'"), 1);
    assert_eq!(f.count("wi_operations WHERE state='checking'"), 0);
    assert!(!f.ready());
    fs::write(f.root.join("release"), "").unwrap();
    wait(|| f.count("lifecycle_integrations") == 3).await;
    fs::write(f.root.join("stop"), "").unwrap();
    assert!(child.wait().await.unwrap().success());
    assert!(f.ready());
    assert_eq!(
        f.count(
            "lifecycle_integrations a JOIN lifecycle_integrations b
        ON a.project_id=b.project_id AND a.mission_commit=b.previous_mission_commit"
        ),
        1
    );
    for file in ["api", "sibling"] {
        assert_eq!(fs::read_to_string(f.tree.join(file)).unwrap(), "worker\n");
    }
}

#[tokio::test]
async fn conflict_preserves_both_refs_and_requires_real_repair() {
    let f = Fixture::new("conflict");
    let old = git(&f.tree, &["rev-parse", "HEAD"]);
    let s = f.open();
    let h = Http::new(&f, s.clone()).await;
    let p = Pump::start(s);
    wait(|| f.count("wi_handled") == 1).await;
    assert_eq!(f.log.lock().unwrap()[0].kind, "integration_conflict");
    assert_eq!(h.read().await["integrations"][0]["state"], "conflict");
    assert!(!f.ready());
    assert_eq!(git(&f.tree, &["rev-parse", "HEAD"]), old);
    assert_eq!(
        git(&f.worker, &["rev-parse", "HEAD"]),
        f.completed.result_commit
    );
    assert_eq!(git(&f.tree, &["status", "--porcelain"]), "");
    let id = Uuid::new_v4().to_string();
    let aid = &f.completed.key.attempt_id;
    let local = f.tree.join("local-notes");
    fs::write(&local, "keep").unwrap();
    h.retry(aid, &id, 409).await;
    assert_eq!(fs::read_to_string(&local).unwrap(), "keep");
    fs::remove_file(local).unwrap();
    fs::write(f.tree.join("tracked"), "base\n").unwrap();
    git(&f.tree, &["commit", "-qam", "repair"]);
    assert_eq!(h.retry(aid, &id, 202).await, json!({ "request_id": id }));
    wait(|| f.ready()).await;
    f.db()
        .execute_batch("UPDATE lifecycle_state SET phase='verify',version=version+1")
        .unwrap();
    h.retry(aid, &id, 200).await;
    assert_eq!(
        h.retry(&Uuid::new_v4().to_string(), &id, 409).await["code"],
        "idempotency_conflict"
    );
    assert_eq!(
        h.retry(
            &Uuid::new_v4().to_string(),
            &Uuid::new_v4().to_string(),
            404
        )
        .await["code"],
        "attempt_not_found"
    );
    p.stop().await.unwrap();
    assert_eq!(f.log.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn fail_closed_dirty_collision_replaced_directory_pin_and_stale_worker() {
    for mode in ["dirty", "collision", "replace", "moved", "pin", "stale"] {
        let f = Fixture::new("fast");
        match mode {
            "dirty" => fs::write(f.tree.join("tracked"), "user").unwrap(),
            "collision" => fs::write(f.tree.join("api"), "user").unwrap(),
            "replace" => {
                fs::rename(&f.tree, f.root.join("away")).unwrap();
                fs::create_dir(&f.tree).unwrap();
            }
            "moved" => {
                git(&f.worker, &["commit", "--allow-empty", "-qm", "new"]);
            }
            "pin" => f
                .db()
                .execute_batch(
                    "UPDATE lifecycle_worker_attempts SET base_commit=lower(hex(randomblob(20)))",
                )
                .unwrap(),
            _ => f
                .db()
                .execute_batch("DELETE FROM lifecycle_current_workers")
                .unwrap(),
        }
        let s = f.open();
        let h = Http::new(&f, s.clone()).await;
        let p = Pump::start(s);
        if mode == "stale" {
            assert_eq!(h.read().await, json!({ "integrations": [] }));
        } else {
            wait(|| f.count("wi_operations WHERE state='needs_attention'") == 1).await;
            assert!(
                !h.read()
                    .await
                    .to_string()
                    .contains(f.root.to_str().unwrap())
            );
        }
        p.stop().await.unwrap();
        assert_eq!(f.count("lifecycle_integrations"), 0);
        if matches!(mode, "dirty" | "collision") {
            let file = if mode == "dirty" { "tracked" } else { "api" };
            assert_eq!(fs::read_to_string(f.tree.join(file)).unwrap(), "user");
        }
    }
}

#[tokio::test]
async fn rollback_and_restart_prove_this_operation_not_just_a_descendant() {
    for mode in ["exact", "moved", "same_tip_foreign_reflog", "stale"] {
        let f = Fixture::new("fast");
        f.db()
            .execute_batch(
                "CREATE TRIGGER abort_receipt BEFORE INSERT ON lifecycle_integrations
            BEGIN SELECT RAISE(ABORT,'simulate disk failure'); END;",
            )
            .unwrap();
        let p = Pump::start(f.open());
        wait(|| git(&f.tree, &["rev-parse", "HEAD"]) == f.completed.result_commit).await;
        wait(|| p.done()).await;
        assert!(p.stop().await.is_err());
        assert_eq!(f.count("wi_operations WHERE state='applying'"), 1);
        assert!(!f.ready());
        f.db().execute_batch("DROP TRIGGER abort_receipt").unwrap();
        if mode == "moved" {
            git(&f.tree, &["commit", "--allow-empty", "-qm", "foreign"]);
        } else if mode == "same_tip_foreign_reflog" {
            git(&f.tree, &["commit", "--allow-empty", "-qm", "foreign"]);
            git(&f.tree, &["reset", "--keep", &f.completed.result_commit]);
        } else if mode == "stale" {
            f.db()
                .execute_batch("DELETE FROM lifecycle_current_workers")
                .unwrap();
        }
        f.park();
        let p = Pump::start(f.open());
        wait(|| f.count("wi_operations WHERE state IN ('integrated','needs_attention')") == 1)
            .await;
        p.stop().await.unwrap();
        assert_eq!(f.ready(), mode == "exact");
        assert_eq!(
            f.count("lifecycle_integrations"),
            i64::from(mode == "exact")
        );
    }
}

#[tokio::test]
async fn concurrent_diff_reads_recovery_park_and_single_frozen_wake() {
    let f = Fixture::new("diff");
    f.park();
    let s = f.open();
    let h = Http::new(&f, s.clone()).await;
    let p = Pump::start(s);
    let url = format!("{}/projects/{}/diff", h.url, f.completed.key.project_id);
    let away = f.root.join("away");
    fs::rename(&f.tree, &away).unwrap();
    tokio::join!(
        h.check(h.client.get(&url), 503),
        h.check(h.client.get(&url), 503)
    );
    fs::rename(&away, &f.tree).unwrap();
    h.check(h.client.get(&url), 200).await;
    assert_eq!(f.count("mission_diff_incidents WHERE active=0"), 1);
    assert_eq!(
        mission_diffs::pending_wakes(&f.data).await.unwrap().len(),
        1
    );
    assert_eq!(f.count("lifecycle_worker_attempts"), 0);
    assert!(f.log.lock().unwrap().is_empty());
    p.stop().await.unwrap();
    f.db()
        .execute_batch("UPDATE lifecycle_state SET resume_required=0,version=version+1")
        .unwrap();
    let p = Pump::start(f.open());
    wait(|| f.count("wi_handled") == 1).await;
    p.stop().await.unwrap();
    let p = Pump::start(f.open());
    h.read().await;
    p.stop().await.unwrap();
    let log = f.log.lock().unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].kind, "diff_unavailable");
    assert_eq!(log[0].build, f.build);
    assert_eq!(
        log[0].selection.configuration.model.as_deref(),
        Some("frozen")
    );
    assert_eq!(f.count("mission_diff_pending_wakes"), 0);
}

#[tokio::test]
async fn uncertain_dispatch_is_auditable_and_never_replayed() {
    let f = Fixture::new("diff");
    let db = f.db();
    db.execute(
        "INSERT INTO mission_diff_incidents VALUES(1,?,?,?,?,'base_unavailable',0)",
        rusqlite::params![
            Uuid::new_v4().to_string(),
            f.build.mission_id,
            f.completed.key.project_id,
            f.build.build_id
        ],
    )
    .unwrap();
    db.execute_batch("INSERT INTO mission_diff_pending_wakes SELECT sequence,incident_id FROM mission_diff_incidents").unwrap();
    let log = f.log.clone();
    let s = wi::open(
        f.data.clone(),
        Arc::new(move |notice, _| {
            let mut calls = log.lock().unwrap();
            calls.push(notice);
            let dispatch = if calls.len() == 1 {
                DispatchState::NotDispatched
            } else {
                DispatchState::Dispatched
            };
            Box::pin(async move {
                Err(RunFailure {
                    code: RunErrorCode::Timeout,
                    dispatch,
                })
            })
        }),
    )
    .unwrap();
    let p = Pump::start(s);
    wait(|| f.count("wi_delivery WHERE state='uncertain' AND reason='timeout'") == 1).await;
    p.stop().await.unwrap();
    let p = Pump::start(f.open());
    tokio::time::sleep(Duration::from_millis(400)).await;
    p.stop().await.unwrap();
    let log = f.log.lock().unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].event_id, log[1].event_id);
    assert_eq!(f.count("wi_handled"), 0);
    assert_eq!(f.count("mission_diff_pending_wakes"), 1);
}

#[tokio::test]
async fn strict_api_is_read_only_until_a_valid_state_bound_retry() {
    let f = Fixture::new("fast");
    let http = Http::new(&f, f.open()).await;
    let attempt = &f.completed.key.attempt_id;
    let route = format!("{}/worker-integrations/{attempt}/retry", http.url);
    let id = Uuid::new_v4().to_string();
    for body in [
        json!([id]).to_string(),
        json!({ "request_id": id, "branch": "main"}).to_string(),
        json!({ "request_id": "bad"}).to_string(),
        " ".repeat(32769),
    ] {
        let request = http
            .client
            .post(&route)
            .header("content-type", "application/json")
            .body(body);
        assert_eq!(
            http.check(request, 400).await,
            json!({ "code": "invalid_request"})
        );
    }
    assert_eq!(http.retry(attempt, &id, 409).await["code"], "stale_state");
    let missing = format!("{}/../{}/worker-integrations", http.url, Uuid::new_v4());
    assert_eq!(
        http.check(http.client.get(missing), 404).await["code"],
        "mission_not_found"
    );
    assert_eq!(f.count("wi_operations"), 0);
    assert_eq!(f.count("wi_retries"), 0);
}

#[tokio::test]
async fn acknowledged_provider_but_rolled_back_outbox_never_resends() {
    let f = Fixture::new("diff");
    let db = f.db();
    db.execute(
        "INSERT INTO mission_diff_incidents VALUES(1,?,?,?,?,'worktree_unavailable',0)",
        rusqlite::params![
            Uuid::new_v4().to_string(),
            f.build.mission_id,
            f.completed.key.project_id,
            f.build.build_id
        ],
    )
    .unwrap();
    db.execute_batch("INSERT INTO mission_diff_pending_wakes SELECT sequence,incident_id FROM mission_diff_incidents;
        CREATE TRIGGER rollback_ack BEFORE DELETE ON mission_diff_pending_wakes
        BEGIN SELECT RAISE(ABORT,'simulate restart'); END;").unwrap();
    let p = Pump::start(f.open());
    wait(|| p.done()).await;
    assert!(p.stop().await.is_err());
    assert_eq!(f.count("wi_delivery WHERE state='dispatching'"), 1);
    assert_eq!(f.count("wi_handled"), 0);
    db.execute_batch("DROP TRIGGER rollback_ack").unwrap();
    let p = Pump::start(f.open());
    tokio::time::sleep(Duration::from_millis(350)).await;
    p.stop().await.unwrap();
    assert_eq!(f.log.lock().unwrap().len(), 1);
    assert_eq!(
        f.count("wi_delivery WHERE state='uncertain' AND reason='host_interrupted'"),
        1
    );
    assert_eq!(f.count("mission_diff_pending_wakes"), 1);
}

#[tokio::test]
async fn production_adapter_uses_private_cwd_frozen_selection_and_stable_event() {
    use sakti_runtime_contract::{RunCompletion, RunEvent, RunPurpose};
    assert!(wi::SCHEMA.contains("CREATE TABLE wi_operations"));
    let f = Fixture::new("conflict");
    let data = f.data.clone();
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = calls.clone();
    let leader = wi::production(
        data.clone(),
        Arc::new(move |req, events, _| {
            assert_eq!(req.purpose, RunPurpose::Specify);
            assert!(req.cwd.starts_with(data.join("leader-cwd")));
            assert!(req.cwd.is_dir());
            assert_eq!(req.selection.configuration.model.as_deref(), Some("frozen"));
            assert!(!req.prompt.contains(data.to_str().unwrap()));
            assert!(req.prompt.contains("integration_conflict"));
            seen.lock().unwrap().push(req.attempt_id);
            Box::pin(async move {
                for _ in 0..20 {
                    events
                        .send(RunEvent::TextDelta("ack".into()))
                        .await
                        .unwrap();
                }
                Ok(RunCompletion {
                    provider_session_id: None,
                })
            })
        }),
    );
    let p = Pump::start(wi::open(f.data.clone(), leader).unwrap());
    wait(|| f.count("wi_handled") == 1).await;
    p.stop().await.unwrap();
    let id: String = f
        .db()
        .query_row("SELECT event_id FROM wi_handled", [], |r| r.get(0))
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![id]);
}
