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

#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../src/db/shared.rs"]
mod db;
use lifecycle_contract::RequestId;
use reylo::sqlx;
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
        let s = f.open().await;
        let h = Http::new(&f, s.clone()).await;
        assert!(!f.ready().await);
        assert_eq!(h.read().await["integrations"][0]["state"], "pending");
        let p = Pump::start(s);
        wait(async || f.ready().await).await;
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
        f.park().await;
        let s = f.open().await;
        let p = Pump::start(s.clone());
        let id = RequestId {
            request_id: Uuid::new_v4().to_string(),
        };
        for _ in 0..2 {
            s.resume(f.build.mission_id.clone(), id.clone())
                .await
                .unwrap();
        }
        assert_eq!(f.count("wi_resumes").await, 1);
        assert_eq!(f.count("lifecycle_state WHERE resume_required=1").await, 1);
        assert_eq!(f.count("lifecycle_reviews").await, 0);
        p.stop().await.unwrap();
        assert_eq!(f.count("lifecycle_integrations").await, 1);
    }
}

#[tokio::test]
async fn sequential_builder_records_the_mission_tip_without_a_worker_checkout() {
    let f = Fixture::new("already");
    let prepared = git(&f.tree, &["rev-parse", "HEAD"]);
    fs::write(f.tree.join("builder-result"), "result\n").unwrap();
    git(&f.tree, &["add", "builder-result"]);
    git(&f.tree, &["commit", "-m", "Builder result"]);
    let tip = git(&f.tree, &["rev-parse", "HEAD"]);
    let branch = git(&f.tree, &["symbolic-ref", "--short", "HEAD"]);
    let mut db = f.db().await;
    sqlx::raw_sql(
        "PRAGMA foreign_keys=OFF;
         CREATE TABLE IF NOT EXISTS orchestration_approvals(mission_id TEXT, revision INTEGER, mode TEXT);
         CREATE TABLE IF NOT EXISTS orchestration_handoffs(build_id TEXT, step_id TEXT);
         INSERT INTO orchestration_approvals(mission_id,revision,mode)
             SELECT mission_id,revision,'seq' FROM build_authorizations;
         INSERT INTO orchestration_handoffs(build_id,step_id)
             SELECT build_id,'builder' FROM build_authorizations;
         UPDATE lifecycle_current_workers SET slice_id='builder' WHERE slice_id='api';",
    )
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE lifecycle_worker_attempts SET slice_id='builder',branch=?,path=?,base_commit=?,
         directory_id=(SELECT directory_id FROM build_members m
             WHERE m.build_id=lifecycle_worker_attempts.build_id AND m.project_id=lifecycle_worker_attempts.project_id)
         WHERE attempt_id=?",
    )
    .bind(&branch)
    .bind(f.tree.to_str())
    .bind(&prepared)
    .bind(&f.completed.key.attempt_id)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("UPDATE lifecycle_completed_attempts SET result_commit=?")
        .bind(&tip)
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO build_operations VALUES(?,?,'approve',?)")
        .bind(Uuid::new_v4().to_string())
        .bind(&f.build.build_id)
        .bind(json!({"specify_commits":{(&f.completed.key.project_id):prepared}}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    drop(db);
    let git_root = git(
        &f.tree,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let repo = std::path::Path::new(&git_root).parent().unwrap();
    git(
        repo,
        &["worktree", "remove", "--", f.worker.to_str().unwrap()],
    );
    let s = f.open().await;
    let p = Pump::start(s);
    wait(async || {
        f.count("lifecycle_integrations WHERE slice_id='builder'")
            .await
            == 1
    })
    .await;
    p.stop().await.unwrap();
    let (before, after): (String, String) = sqlx::query_as(
        "SELECT previous_mission_commit,mission_commit FROM lifecycle_integrations WHERE slice_id='builder'",
    )
    .fetch_one(&mut f.db().await)
    .await
    .unwrap();
    assert_eq!(before, prepared);
    assert_eq!(after, tip);
    assert_eq!(git(&f.tree, &["rev-parse", "HEAD"]), tip);
    assert!(!f.worker.exists());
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
        .await
        .unwrap(),
    );
    wait(async || root.join("stop").exists()).await;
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
    wait(async || f.root.join("at-cas").exists()).await;
    wait(async || {
        f.count("lifecycle_integrations WHERE slice_id='other'")
            .await
            == 1
    })
    .await;
    assert_eq!(f.count("wi_operations WHERE state='applying'").await, 1);
    assert_eq!(f.count("wi_operations WHERE state='checking'").await, 0);
    assert!(!f.ready().await);
    fs::write(f.root.join("release"), "").unwrap();
    wait(async || f.count("lifecycle_integrations").await == 3).await;
    fs::write(f.root.join("stop"), "").unwrap();
    assert!(child.wait().await.unwrap().success());
    assert!(f.ready().await);
    assert_eq!(
        f.count(
            "lifecycle_integrations a JOIN lifecycle_integrations b
        ON a.project_id=b.project_id AND a.mission_commit=b.previous_mission_commit"
        )
        .await,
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
    let s = f.open().await;
    let h = Http::new(&f, s.clone()).await;
    let p = Pump::start(s);
    wait(async || f.count("wi_handled").await == 1).await;
    assert_eq!(f.log.lock().unwrap()[0].kind, "integration_conflict");
    assert_eq!(h.read().await["integrations"][0]["state"], "conflict");
    assert!(!f.ready().await);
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
    wait(async || f.ready().await).await;
    f.execute("UPDATE lifecycle_state SET phase='verify',version=version+1")
        .await;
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
            "pin" => {
                f.execute(
                    "UPDATE lifecycle_worker_attempts SET base_commit=lower(hex(randomblob(20)))",
                )
                .await
            }
            _ => f.execute("DELETE FROM lifecycle_current_workers").await,
        }
        let s = f.open().await;
        let h = Http::new(&f, s.clone()).await;
        let p = Pump::start(s);
        if mode == "stale" {
            assert_eq!(h.read().await, json!({ "integrations": [] }));
        } else {
            wait(async || f.count("wi_operations WHERE state='needs_attention'").await == 1).await;
            assert!(
                !h.read()
                    .await
                    .to_string()
                    .contains(f.root.to_str().unwrap())
            );
        }
        p.stop().await.unwrap();
        assert_eq!(f.count("lifecycle_integrations").await, 0);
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
        f.execute(
            "CREATE TRIGGER abort_receipt BEFORE INSERT ON lifecycle_integrations
            BEGIN SELECT RAISE(ABORT,'simulate disk failure'); END;",
        )
        .await;
        let p = Pump::start(f.open().await);
        wait(async || git(&f.tree, &["rev-parse", "HEAD"]) == f.completed.result_commit).await;
        wait(async || p.done()).await;
        assert!(p.stop().await.is_err());
        assert_eq!(f.count("wi_operations WHERE state='applying'").await, 1);
        assert!(!f.ready().await);
        f.execute("DROP TRIGGER abort_receipt").await;
        if mode == "moved" {
            git(&f.tree, &["commit", "--allow-empty", "-qm", "foreign"]);
        } else if mode == "same_tip_foreign_reflog" {
            git(&f.tree, &["commit", "--allow-empty", "-qm", "foreign"]);
            git(&f.tree, &["reset", "--keep", &f.completed.result_commit]);
        } else if mode == "stale" {
            f.execute("DELETE FROM lifecycle_current_workers").await;
        }
        f.park().await;
        let p = Pump::start(f.open().await);
        wait(async || {
            f.count("wi_operations WHERE state IN ('integrated','needs_attention')")
                .await
                == 1
        })
        .await;
        p.stop().await.unwrap();
        assert_eq!(f.ready().await, mode == "exact");
        assert_eq!(
            f.count("lifecycle_integrations").await,
            i64::from(mode == "exact")
        );
    }
}

#[tokio::test]
async fn concurrent_diff_reads_recovery_park_and_single_frozen_wake() {
    let f = Fixture::new("diff");
    f.park().await;
    let s = f.open().await;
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
    assert_eq!(f.count("mission_diff_incidents WHERE active=0").await, 1);
    assert_eq!(
        mission_diffs::pending_wakes(&f.data).await.unwrap().len(),
        1
    );
    assert_eq!(f.count("lifecycle_worker_attempts").await, 0);
    assert!(f.log.lock().unwrap().is_empty());
    p.stop().await.unwrap();
    f.execute("UPDATE lifecycle_state SET resume_required=0,version=version+1")
        .await;
    let p = Pump::start(f.open().await);
    wait(async || f.count("wi_handled").await == 1).await;
    p.stop().await.unwrap();
    let p = Pump::start(f.open().await);
    h.read().await;
    p.stop().await.unwrap();
    {
        let log = f.log.lock().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].kind, "diff_unavailable");
        assert_eq!(log[0].build, f.build);
        assert_eq!(
            log[0].selection.configuration.model.as_deref(),
            Some("frozen")
        );
    }
    assert_eq!(f.count("mission_diff_pending_wakes").await, 0);
}

#[tokio::test]
async fn uncertain_dispatch_is_auditable_and_never_replayed() {
    let f = Fixture::new("diff");
    reylo::sqlx::query("INSERT INTO mission_diff_incidents VALUES(1,?,?,?,?,'base_unavailable',0)")
        .bind(Uuid::new_v4().to_string())
        .bind(&f.build.mission_id)
        .bind(&f.completed.key.project_id)
        .bind(&f.build.build_id)
        .execute(&mut f.db().await)
        .await
        .unwrap();
    f.execute("INSERT INTO mission_diff_pending_wakes SELECT sequence,incident_id FROM mission_diff_incidents").await;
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
    .await
    .unwrap();
    let p = Pump::start(s);
    wait(async || {
        f.count("wi_delivery WHERE state='uncertain' AND reason='timeout'")
            .await
            == 1
    })
    .await;
    p.stop().await.unwrap();
    let p = Pump::start(f.open().await);
    tokio::time::sleep(Duration::from_millis(400)).await;
    p.stop().await.unwrap();
    {
        let log = f.log.lock().unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].event_id, log[1].event_id);
    }
    assert_eq!(f.count("wi_handled").await, 0);
    assert_eq!(f.count("mission_diff_pending_wakes").await, 1);
}

#[tokio::test]
async fn strict_api_is_read_only_until_a_valid_state_bound_retry() {
    let f = Fixture::new("fast");
    let http = Http::new(&f, f.open().await).await;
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
    assert_eq!(f.count("wi_operations").await, 0);
    assert_eq!(f.count("wi_retries").await, 0);
}

#[tokio::test]
async fn acknowledged_provider_but_rolled_back_outbox_never_resends() {
    let f = Fixture::new("diff");
    reylo::sqlx::query(
        "INSERT INTO mission_diff_incidents VALUES(1,?,?,?,?,'worktree_unavailable',0)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&f.build.mission_id)
    .bind(&f.completed.key.project_id)
    .bind(&f.build.build_id)
    .execute(&mut f.db().await)
    .await
    .unwrap();
    f.execute("INSERT INTO mission_diff_pending_wakes SELECT sequence,incident_id FROM mission_diff_incidents;
        CREATE TRIGGER rollback_ack BEFORE DELETE ON mission_diff_pending_wakes
        BEGIN SELECT RAISE(ABORT,'simulate restart'); END;").await;
    let p = Pump::start(f.open().await);
    wait(async || p.done()).await;
    assert!(p.stop().await.is_err());
    assert_eq!(f.count("wi_delivery WHERE state='dispatching'").await, 1);
    assert_eq!(f.count("wi_handled").await, 0);
    f.execute("DROP TRIGGER rollback_ack").await;
    let p = Pump::start(f.open().await);
    tokio::time::sleep(Duration::from_millis(350)).await;
    p.stop().await.unwrap();
    assert_eq!(f.log.lock().unwrap().len(), 1);
    assert_eq!(
        f.count("wi_delivery WHERE state='uncertain' AND reason='host_interrupted'")
            .await,
        1
    );
    assert_eq!(f.count("mission_diff_pending_wakes").await, 1);
}

#[tokio::test]
async fn leader_port_receives_the_frozen_selection_and_stable_event() {
    let f = Fixture::new("conflict");
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = calls.clone();
    let leader: wi::LeaderPort = Arc::new(move |notice, _| {
        assert_eq!(
            notice.selection.configuration.model.as_deref(),
            Some("frozen")
        );
        assert_eq!(notice.kind, "integration_conflict");
        seen.lock().unwrap().push(notice.event_id);
        Box::pin(async { Ok(()) })
    });
    let p = Pump::start(wi::open(f.data.clone(), leader).await.unwrap());
    wait(async || f.count("wi_handled").await == 1).await;
    p.stop().await.unwrap();
    let id: String = reylo::sqlx::query_scalar("SELECT event_id FROM wi_handled")
        .fetch_one(&mut f.db().await)
        .await
        .unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![id]);
}
