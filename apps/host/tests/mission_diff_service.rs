//! Run the same router as production without assembling unrelated Host services.
#[allow(
    dead_code,
    reason = "Standalone service uses one Host connection policy"
)]
#[path = "../src/db/shared.rs"]
mod db;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;

use std::{
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::PathBuf,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use mission_diff_fixtures::{BUILD, Fixture, Http, MISSION, OTHER, PROJECT, git};
use rusqlite::{Connection, params};
use sakti_mission_diff::{DiffError, read_diff};
use serde_json::json;

#[tokio::test]
async fn pinned_layers_lossless_names_and_read_only_git_state() {
    let f = Fixture::new();
    let http = f.serve().await;
    let clean = http
        .get(&MISSION.to_uppercase(), &PROJECT.to_uppercase(), 200)
        .await;
    for layer in ["integrated", "staged", "unstaged", "untracked"] {
        assert_eq!(clean[layer], json!({"entries":[],"incomplete":false}));
    }
    fs::write(f.tree.join("tracked"), "integrated\n").unwrap();
    git(&f.tree, &["commit", "-qam", "integrate"]);
    fs::write(f.tree.join("tracked"), "staged\n").unwrap();
    git(&f.tree, &["add", "tracked"]);
    fs::write(f.tree.join("tracked"), "unstaged\n").unwrap();
    fs::write(f.project.join("tracked"), "not the pin\n").unwrap();
    git(&f.project, &["commit", "-qam", "advance main"]);
    fs::write(f.tree.join("private.ignored"), "hidden").unwrap();
    fs::write(f.tree.join("binary"), [0, 1, 2]).unwrap();
    symlink(&f.project, f.tree.join("link")).unwrap();
    for name in [b"x\n\xfe", b"x\n\xff"] {
        fs::write(f.tree.join(OsStr::from_bytes(name)), "local\n").unwrap();
    }
    let index = PathBuf::from(git(&f.tree, &["rev-parse", "--absolute-git-dir"])).join("index");
    let before = || {
        (
            git(&f.tree, &["show-ref"]),
            git(&f.tree, &["symbolic-ref", "HEAD"]),
            fs::read(&index).unwrap(),
            fs::read(f.tree.join("tracked")).unwrap(),
        )
    };
    let state = before();
    let diff = http.snapshot().await;
    assert_eq!(before(), state);
    assert_eq!(diff["base_commit"], f.base);
    assert_eq!(diff["head_commit"], git(&f.tree, &["rev-parse", "HEAD"]));
    for (layer, expected) in [
        ("integrated", "-base\n+integrated"),
        ("staged", "-integrated\n+staged"),
        ("unstaged", "-staged\n+unstaged"),
    ] {
        let rows = diff[layer]["entries"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["path"], "tracked");
        assert_eq!(rows[0]["kind"], "modified");
        let text = &rows[0]["content"];
        assert_eq!(text["kind"], "text");
        assert_eq!(text["truncated"], false);
        assert!(text["patch"].as_str().unwrap().contains(expected));
    }
    let rows = diff["untracked"]["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["content"], json!({"kind":"binary"}));
    assert_eq!(rows[1]["content"], json!({"kind":"unavailable"}));
    assert_eq!(rows[2]["path"], rows[3]["path"]);
    assert_eq!(rows[2]["path_hex"], "780afe");
    assert_eq!(rows[3]["path_hex"], "780aff");
    assert_eq!(rows[3]["kind"], "added");
    assert!(!diff.to_string().contains(f.data.to_str().unwrap()));
    assert!(!diff.to_string().contains(f.project.to_str().unwrap()));
    assert!(f.wakes().await.is_empty());
}

#[tokio::test]
async fn entry_and_text_limits_are_explicit() {
    let f = Fixture::new();
    for n in 0..513 {
        let bytes = if n < 10 { 40 * 1024 } else { 1 };
        fs::write(f.tree.join(format!("file{n:03}")), vec![b'a'; bytes]).unwrap();
    }
    let diff = f.serve().await.snapshot().await;
    let rows = diff["untracked"]["entries"].as_array().unwrap();
    assert_eq!(diff["untracked"]["incomplete"], true);
    assert_eq!(rows.len(), 512);
    let mut total = 0;
    for row in rows {
        let content = &row["content"];
        let len = content["patch"].as_str().unwrap().len();
        assert!(len <= 32 * 1024);
        total += len;
    }
    assert_eq!(rows[0]["content"]["truncated"], true);
    assert_eq!(total, 256 * 1024);
}

#[tokio::test]
async fn malformed_missing_and_not_ready_are_not_incidents() {
    let f = Fixture::new();
    let http = f.serve().await;
    for (mission, project, status, code) in [
        ("bad", PROJECT, 400, "invalid_request"),
        (MISSION, "%FF", 400, "invalid_request"),
        (OTHER, PROJECT, 404, "mission_not_found"),
        (MISSION, OTHER, 404, "project_not_in_mission"),
    ] {
        assert_eq!(
            http.get(mission, project, status).await,
            json!({"code":code})
        );
    }
    let db = f.db();
    db.execute_batch("UPDATE build_members SET state='creating';")
        .unwrap();
    http.error(409, "worktree_not_ready").await;
    db.execute_batch(
        "UPDATE build_members SET state='ready';
         UPDATE build_authorizations SET state='preparing';",
    )
    .unwrap();
    http.error(409, "worktree_not_ready").await;
    db.execute_batch(
        "DELETE FROM build_members; DELETE FROM build_authorizations;
         UPDATE mission_delivery_gate SET build_id=NULL;",
    )
    .unwrap();
    http.error(404, "build_not_found").await;
    assert!(f.wakes().await.is_empty());
}

#[tokio::test]
async fn concurrent_outage_reopen_recovery_and_recurrence() {
    let f = Fixture::new();
    let moved = f.data.join("away");
    fs::rename(&f.tree, &moved).unwrap();
    // Both requests must have loaded the ready ledger before either completes Git.
    let gate = Barrier::new(2);
    let calls = AtomicUsize::new(0);
    let http = Http::new(mission_diffs::with_reader(
        f.data.clone(),
        move |id, limits| {
            if calls.fetch_add(1, Ordering::SeqCst) < 2 {
                gate.wait();
            }
            read_diff(id, limits)
        },
    ))
    .await;
    tokio::join!(
        http.error(503, "worktree_unavailable"),
        http.error(503, "worktree_unavailable"),
    );
    let first = f.wakes().await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].mission_id, MISSION);
    assert_eq!(first[0].project_id, PROJECT);
    assert_eq!(f.counts(), (1, 1, 1));
    drop(http);
    let http = f.serve().await;
    http.error(503, "worktree_unavailable").await;
    assert_eq!(f.wakes().await, first);
    fs::rename(&moved, &f.tree).unwrap();
    http.snapshot().await;
    assert_eq!(f.counts(), (1, 0, 1));
    fs::rename(&f.tree, &moved).unwrap();
    http.error(503, "worktree_unavailable").await;
    let second = f.wakes().await;
    assert_eq!(f.counts(), (2, 1, 2));
    assert_eq!(second[0], first[0]);
    assert_ne!(second[1].incident_id, first[0].incident_id);
}

#[tokio::test]
async fn a_stale_success_cannot_close_a_newer_outage() {
    let f = Fixture::new();
    let ready = Arc::new(tokio::sync::Notify::new());
    let started = ready.clone();
    let (resume, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let router = mission_diffs::with_reader(f.data.clone(), move |id, limits| {
        let snapshot = read_diff(id, limits)?;
        started.notify_one();
        wait.lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        Ok(snapshot)
    });
    let old = Http::new(router).await;
    let new = f.serve().await;
    tokio::join!(old.error(409, "changed_during_read"), async {
        tokio::time::timeout(Duration::from_secs(5), ready.notified())
            .await
            .unwrap();
        fs::rename(&f.tree, f.data.join("away")).unwrap();
        new.error(503, "worktree_unavailable").await;
        resume.send(()).unwrap();
    });
    assert_eq!(f.counts(), (1, 1, 1));
}

#[tokio::test]
async fn pinned_base_and_wake_insertion_rollback() {
    let f = Fixture::new();
    let db = f.db();
    db.execute("UPDATE build_members SET base_commit=?", ["0".repeat(40)])
        .unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_wake BEFORE INSERT ON mission_diff_pending_wakes
         BEGIN SELECT RAISE(ABORT, 'private store detail'); END;",
    )
    .unwrap();
    let http = f.serve().await;
    http.error(503, "store_unavailable").await;
    assert_eq!(f.counts(), (0, 0, 0));
    db.execute_batch("DROP TRIGGER refuse_wake;").unwrap();
    http.error(503, "base_unavailable").await;
    assert_eq!(f.wakes().await.len(), 1);
    db.execute("UPDATE build_members SET base_commit=?", [&f.base])
        .unwrap();
    http.snapshot().await;
    assert_eq!(f.counts(), (1, 0, 1));
    db.execute_batch("DROP TABLE mission_diff_pending_wakes; DROP TABLE mission_diff_incidents;")
        .unwrap();
    http.error(503, "store_unavailable").await;
}

#[tokio::test]
async fn stale_build_or_identity_cannot_open_an_incident_or_return_a_snapshot() {
    for change in [
        "BEGIN; PRAGMA defer_foreign_keys=ON;
         UPDATE mission_delivery_gate SET build_id='new';
         UPDATE build_authorizations SET build_id='new';
         UPDATE build_members SET build_id='new'; COMMIT;",
        "UPDATE build_members SET directory_id='1:2';",
        "UPDATE build_members SET branch='elsewhere';",
        "UPDATE build_members SET base_commit='bad';",
        "UPDATE build_members SET projection_id='3:4';",
        "UPDATE build_members SET state='creating';",
        "UPDATE build_members SET location=location || ' ';",
        "UPDATE build_members SET path=path || '/gone';",
    ] {
        let f = Fixture::new();
        let db = f.data.join("host.sqlite3");
        let calls = AtomicUsize::new(0);
        let http = Http::new(mission_diffs::with_reader(f.data.clone(), move |_, _| {
            if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                Connection::open(&db)
                    .unwrap()
                    .execute_batch(change)
                    .unwrap();
            }
            Err(DiffError::WorktreeUnavailable)
        }))
        .await;
        http.error(409, "changed_during_read").await;
        assert_eq!(f.counts(), (0, 0, 0));
    }
    let f = Fixture::new();
    let db = f.data.join("host.sqlite3");
    let http = Http::new(mission_diffs::with_reader(
        f.data.clone(),
        move |id, limits| {
            let diff = read_diff(id, limits)?;
            Connection::open(&db)
                .unwrap()
                .execute_batch("UPDATE build_members SET state='creating';")
                .unwrap();
            Ok(diff)
        },
    ))
    .await;
    http.error(409, "changed_during_read").await;
    assert!(f.wakes().await.is_empty());
}

#[tokio::test]
async fn transient_evidence_never_wakes() {
    let f = Fixture::new();
    for (error, status, code) in [
        (DiffError::ChangedDuringRead, 409, "changed_during_read"),
        (DiffError::TimedOut, 503, "diff_timeout"),
        (DiffError::GitFailed, 503, "diff_failed"),
        (DiffError::InvalidInput, 503, "diff_failed"),
    ] {
        let router = mission_diffs::with_reader(f.data.clone(), move |_, _| Err(error));
        let http = Http::new(router).await;
        http.error(status, code).await;
    }
    let calls = AtomicUsize::new(0);
    let http = Http::new(mission_diffs::with_reader(
        f.data.clone(),
        move |id, limits| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(DiffError::WorktreeUnavailable);
            }
            read_diff(id, limits)
        },
    ))
    .await;
    http.error(409, "changed_during_read").await;
    git(
        &f.tree,
        &["config", "filter.example.clean", "not-a-program"],
    );
    f.serve().await.error(503, "diff_failed").await;
    assert_eq!(f.counts(), (0, 0, 0));
}

#[tokio::test]
async fn pending_is_ordered_bounded_and_non_consuming() {
    let f = Fixture::new();
    let db = f.db();
    for n in 0..101 {
        let id = uuid::Uuid::from_u128(101 - n).to_string();
        db.execute(
            "INSERT INTO mission_diff_incidents(incident_id,mission_id,project_id,build_id,reason,active)
             VALUES(?,?,?,?,'base_unavailable',0)",
            params![id, MISSION, PROJECT, BUILD],
        )
        .unwrap();
        db.execute(
            "INSERT INTO mission_diff_pending_wakes(incident_id) VALUES(?)",
            [&id],
        )
        .unwrap();
    }
    let wakes = f.wakes().await;
    assert_eq!(wakes.len(), 100);
    assert_eq!(wakes[0].incident_id, uuid::Uuid::from_u128(101).to_string());
    assert_eq!(wakes[99].incident_id, uuid::Uuid::from_u128(2).to_string());
    assert_eq!(wakes, f.wakes().await);
}
