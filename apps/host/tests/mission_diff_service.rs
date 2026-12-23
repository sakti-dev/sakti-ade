//! Run the same router as production without assembling unrelated Host services.
#[allow(
    dead_code,
    reason = "Standalone service uses one Host connection policy"
)]
#[path = "../src/db/shared.rs"]
mod db;
#[allow(dead_code)]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[allow(dead_code)]
#[path = "../src/projects/mod.rs"]
mod projects;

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
use reylo::sqlx::{
    self,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use sakti_mission_diff::{DiffError, read_diff};
use serde_json::json;

fn exec_sql_sync(path: &std::path::Path, sql: &str) {
    let path = path.to_path_buf();
    let sql = sql.to_owned();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let db = SqlitePoolOptions::new()
                    .max_connections(1)
                    .connect_with(SqliteConnectOptions::new().filename(path))
                    .await
                    .unwrap();
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                    .execute(&db)
                    .await
                    .unwrap();
                db.close().await;
            });
    })
    .join()
    .unwrap();
}

#[tokio::test]
async fn mission_git_collects_current_workers_and_omits_integrated_attempts() {
    let f = Fixture::new();
    let db = f.db().await;
    for schema in [
        include_str!("fixtures/schema/work-slices.sql"),
        include_str!("fixtures/schema/lifecycle.sql"),
        include_str!("fixtures/schema/toolkit-lifecycle.sql"),
    ] {
        sqlx::raw_sql(schema).execute(&db).await.unwrap();
    }
    sqlx::query("UPDATE mission_members SET project_json=? WHERE mission_id=?")
        .bind(json!({"name":"API"}).to_string())
        .bind(MISSION)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO slice_generations VALUES(?,'generation','ready',NULL,?)")
        .bind(BUILD)
        .bind(
            json!({"slices":[
                {"id":"one","title":"API implementation"},
                {"id":"two","title":"Release smoke tests"}
            ]})
            .to_string(),
        )
        .execute(&db)
        .await
        .unwrap();

    fs::write(f.tree.join("integrated.txt"), "Mission result\n").unwrap();
    git(&f.tree, &["add", "integrated.txt"]);
    git(&f.tree, &["commit", "-qm", "integrate"]);
    let mission_tip = git(&f.tree, &["rev-parse", "HEAD"]);
    let prep_path = f.data.join("missions").join(MISSION).join("workers");
    fs::create_dir_all(&prep_path).unwrap();
    let one = "eed01234-0000-4000-8000-000000000001";
    let two = "eed01234-0000-4000-8000-000000000002";
    for (slice, id, text) in [("one", one, "API edit\n"), ("two", two, "Test edit\n")] {
        let branch = format!("worker-{slice}");
        let path = prep_path.join(id);
        let path = path.to_str().unwrap();
        git(
            &f.project,
            &["worktree", "add", "-qb", &branch, path, &f.base],
        );
        fs::write(PathBuf::from(path).join("tracked"), text).unwrap();
        if slice == "one" {
            git(PathBuf::from(path).as_path(), &["add", "tracked"]);
        }
        let metadata = fs::metadata(path).unwrap();
        sqlx::query(
            "INSERT INTO lifecycle_worker_attempts VALUES(?,?,?,?,?,?,?,?,'running',1,'full_access',NULL)",
        )
        .bind(id)
        .bind(BUILD)
        .bind(slice)
        .bind(PROJECT)
        .bind(&f.base)
        .bind(&branch)
        .bind(path)
        .bind(format!(
            "{}:{}",
            std::os::unix::fs::MetadataExt::dev(&metadata),
            std::os::unix::fs::MetadataExt::ino(&metadata)
        ))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)")
            .bind(BUILD)
            .bind(slice)
            .bind(PROJECT)
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }

    let http = f.serve().await;
    let read = || http.mission_route(MISSION, "git", 200);
    let snapshot = read().await;
    let project = &snapshot["projects"][0];
    assert_eq!(project["name"], "API");
    assert_eq!(
        project["changes"]["integrated"]["entries"][0]["path"],
        "integrated.txt"
    );
    assert_eq!(project["workers"][0]["title"], "API implementation");
    assert_eq!(
        project["workers"][0]["changes"]["staged"]["entries"][0]["path"],
        "tracked"
    );
    assert_eq!(
        project["workers"][1]["changes"]["unstaged"]["entries"][0]["path"],
        "tracked"
    );
    assert!(!snapshot.to_string().contains(f.data.to_str().unwrap()));
    http.mission_route(OTHER, "git", 404).await;

    sqlx::query("INSERT INTO lifecycle_completed_attempts VALUES(?,?)")
        .bind(one)
        .bind(&mission_tip)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_integrations VALUES(?,?,?,?,?,?)")
        .bind(BUILD)
        .bind("one")
        .bind(PROJECT)
        .bind(one)
        .bind(&f.base)
        .bind(&mission_tip)
        .execute(&db)
        .await
        .unwrap();
    let updated = read().await;
    let workers = updated["projects"][0]["workers"].as_array().unwrap();
    assert_eq!(workers.len(), 1);
    assert_eq!(workers[0]["attempt_id"], two);
    let historical = http
        .mission_route(MISSION, &format!("git?attempt={one}"), 200)
        .await;
    let scoped = &historical["projects"][0];
    assert!(scoped["changes"].is_null());
    assert_eq!(scoped["workers"].as_array().unwrap().len(), 1);
    assert_eq!(scoped["workers"][0]["attempt_id"], one);
    assert_eq!(
        scoped["workers"][0]["changes"]["staged"]["entries"][0]["path"],
        "tracked"
    );

    let review = "eed01234-0000-4000-8000-000000000003";
    sqlx::query("INSERT INTO lifecycle_state VALUES(?,'in_review',1,1,?,0,NULL)")
        .bind(BUILD)
        .bind(review)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO lifecycle_reviews VALUES(?,?,1,?,NULL)")
        .bind(review)
        .bind(BUILD)
        .bind(
            json!({
              "build": {"mission_id":MISSION,"build_id":BUILD,"spec_revision":1},
              "review_id":review,"round":1,"projects":[{
               "project_id":PROJECT,"mission_commit":mission_tip,"target_branch":"refs/heads/main",
               "target_commit":f.base,"merged_commit":null,
              }],
            })
            .to_string(),
        )
        .execute(&db)
        .await
        .unwrap();
    fs::write(f.tree.join("unreviewed"), "local edit").unwrap();
    let read_review = || async {
        http.mission_route(MISSION, &format!("git?review={review}"), 200)
            .await
    };
    let verified = read_review().await;
    let verified = &verified["projects"][0];
    assert_eq!(
        verified["changes"]["integrated"]["entries"][0]["path"],
        "integrated.txt"
    );
    assert_eq!(verified["changes"]["untracked"]["entries"], json!([]));
    assert_eq!(verified["workers"], json!([]));
    git(&f.tree, &["add", "unreviewed"]);
    git(&f.tree, &["commit", "-qm", "unreviewed"]);
    assert_eq!(read_review().await["projects"][0]["status"], "unavailable");
    assert!(f.wakes().await.is_empty());
}

#[tokio::test]
async fn files_use_only_the_ready_mission_worktree_even_when_build_failed() {
    let f = Fixture::new();
    fs::write(f.tree.join("tracked"), "Mission source").unwrap();
    fs::write(f.tree.join("status.txt"), "v2").unwrap();
    fs::write(f.tree.join("private.ignored"), "ignored").unwrap();
    symlink(&f.project, f.tree.join("outside")).unwrap();
    sqlx::raw_sql("UPDATE build_authorizations SET state='failed',error='project_unavailable'")
        .execute(&f.db().await)
        .await
        .unwrap();
    let http = f.serve().await;
    let list = http.route(MISSION, PROJECT, "files", 200).await;
    let paths = list["paths"].as_array().unwrap();
    assert!(paths.contains(&json!("status.txt")));
    assert!(!paths.contains(&json!("private.ignored")));
    assert!(!paths.contains(&json!("outside")));
    assert_eq!(
        http.route(MISSION, PROJECT, "files?path=tracked", 200)
            .await,
        json!({"source":"Mission source"})
    );
    http.route(MISSION, PROJECT, "files?path=outside%2Ftracked", 422)
        .await;
    http.route(MISSION, PROJECT, "files?path=%2E%2E%2Ftracked", 400)
        .await;
    http.route(MISSION, PROJECT, "files?path=.git", 400).await;
    http.route(MISSION, OTHER, "files", 404).await;
    sqlx::raw_sql("UPDATE build_members SET state='creating'")
        .execute(&f.db().await)
        .await
        .unwrap();
    http.route(MISSION, PROJECT, "files", 409).await;
    assert!(f.wakes().await.is_empty());
}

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
    let db = f.db().await;
    sqlx::raw_sql("UPDATE build_members SET state='creating';")
        .execute(&db)
        .await
        .unwrap();
    http.error(409, "worktree_not_ready").await;
    sqlx::raw_sql(
        "UPDATE build_members SET state='ready';
         UPDATE build_authorizations SET state='preparing';",
    )
    .execute(&db)
    .await
    .unwrap();
    http.error(409, "worktree_not_ready").await;
    sqlx::raw_sql(
        "DELETE FROM build_members; DELETE FROM build_authorizations;
         UPDATE mission_delivery_gate SET build_id=NULL;",
    )
    .execute(&db)
    .await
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
    assert_eq!(f.counts().await, (1, 1, 1));
    drop(http);
    let http = f.serve().await;
    http.error(503, "worktree_unavailable").await;
    assert_eq!(f.wakes().await, first);
    fs::rename(&moved, &f.tree).unwrap();
    http.snapshot().await;
    assert_eq!(f.counts().await, (1, 0, 1));
    fs::rename(&f.tree, &moved).unwrap();
    http.error(503, "worktree_unavailable").await;
    let second = f.wakes().await;
    assert_eq!(f.counts().await, (2, 1, 2));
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
    assert_eq!(f.counts().await, (1, 1, 1));
}

#[tokio::test]
async fn pinned_base_and_wake_insertion_rollback() {
    let f = Fixture::new();
    let db = f.db().await;
    sqlx::query("UPDATE build_members SET base_commit=?")
        .bind("0".repeat(40))
        .execute(&db)
        .await
        .unwrap();
    sqlx::raw_sql(
        "CREATE TRIGGER refuse_wake BEFORE INSERT ON mission_diff_pending_wakes
         BEGIN SELECT RAISE(ABORT, 'private store detail'); END;",
    )
    .execute(&db)
    .await
    .unwrap();
    let http = f.serve().await;
    http.error(503, "store_unavailable").await;
    assert_eq!(f.counts().await, (0, 0, 0));
    sqlx::raw_sql("DROP TRIGGER refuse_wake;")
        .execute(&db)
        .await
        .unwrap();
    http.error(503, "base_unavailable").await;
    assert_eq!(f.wakes().await.len(), 1);
    sqlx::query("UPDATE build_members SET base_commit=?")
        .bind(&f.base)
        .execute(&db)
        .await
        .unwrap();
    http.snapshot().await;
    assert_eq!(f.counts().await, (1, 0, 1));
    sqlx::raw_sql("DROP TABLE mission_diff_pending_wakes; DROP TABLE mission_diff_incidents;")
        .execute(&db)
        .await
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
        "UPDATE build_members SET state='creating';",
        "UPDATE build_members SET location=location || ' ';",
        "UPDATE build_members SET path=path || '/gone';",
    ] {
        let f = Fixture::new();
        let db = f.data.join("host.sqlite3");
        let calls = AtomicUsize::new(0);
        let http = Http::new(mission_diffs::with_reader(f.data.clone(), move |_, _| {
            if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                exec_sql_sync(&db, change);
            }
            Err(DiffError::WorktreeUnavailable)
        }))
        .await;
        http.error(409, "changed_during_read").await;
        assert_eq!(f.counts().await, (0, 0, 0));
    }
    let f = Fixture::new();
    let db = f.data.join("host.sqlite3");
    let http = Http::new(mission_diffs::with_reader(
        f.data.clone(),
        move |id, limits| {
            let diff = read_diff(id, limits)?;
            exec_sql_sync(&db, "UPDATE build_members SET state='creating';");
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
    assert_eq!(f.counts().await, (0, 0, 0));
}

#[tokio::test]
async fn pending_is_ordered_bounded_and_non_consuming() {
    let f = Fixture::new();
    let db = f.db().await;
    for n in 0..101 {
        let id = uuid::Uuid::from_u128(101 - n).to_string();
        sqlx::query(
            "INSERT INTO mission_diff_incidents(incident_id,mission_id,project_id,build_id,reason,active)
             VALUES(?,?,?,?,'base_unavailable',0)",
        )
        .bind(&id)
        .bind(MISSION)
        .bind(PROJECT)
        .bind(BUILD)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO mission_diff_pending_wakes(incident_id) VALUES(?)")
            .bind(&id)
            .execute(&db)
            .await
            .unwrap();
    }
    let wakes = f.wakes().await;
    assert_eq!(wakes.len(), 100);
    assert_eq!(wakes[0].incident_id, uuid::Uuid::from_u128(101).to_string());
    assert_eq!(wakes[99].incident_id, uuid::Uuid::from_u128(2).to_string());
    assert_eq!(wakes, f.wakes().await);
}
