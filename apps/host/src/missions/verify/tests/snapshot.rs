//! Real linked worktrees, SQLite claims and a controlled transport. No
//! provider, user credentials, filesystem tools or server discovery.
use std::{
    fs,
    future::Future,
    os::unix::fs::symlink,
    sync::{Arc, OnceLock},
};

use reylo::sqlx::{self, Connection as _};
use sakti_runtime_contract::{RunCompletion, RunEvent, RunPort, RunPurpose};
use tokio::sync::watch;

use super::fixtures::{Fixture, M, P, Q, cases, git, id, tick};
use crate::mission_verify::{Ports, Service, SnapshotGrant, SnapshotRead};

async fn checked<F, Fut>(fixture: &Fixture, check: F) -> Service
where
    F: Fn(SnapshotRead, watch::Receiver<bool>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let check = Arc::new(check);
    let grant: SnapshotGrant = Arc::new(move |attempt, selection, read| {
        let attempt = attempt.to_owned();
        let selection = selection.clone();
        let check = check.clone();
        let port: RunPort = Arc::new(move |request, output, stop| {
            assert_eq!(request.purpose, RunPurpose::Verify);
            assert_eq!(request.attempt_id, attempt);
            assert_eq!(request.selection, selection);
            assert!(request.history.is_empty());
            assert!(fs::read_dir(&request.cwd).unwrap().next().is_none());
            assert!(request.instructions.contains("read_review_file"));
            assert!(!request.instructions.contains("propose_repair_slices"));
            assert!(
                !request
                    .instructions
                    .contains(request.data_dir.to_str().unwrap())
            );
            let exercise = check(read.clone(), stop);
            Box::pin(async move {
                exercise.await;
                // A plausible pass must not mask incomplete evidence.
                output
                    .send(RunEvent::TextDelta(cases()["pass"].to_string()))
                    .await
                    .unwrap();
                Ok(RunCompletion {
                    provider_session_id: None,
                })
            })
        });
        port
    });
    let fallback: RunPort = Arc::new(|_, _, _| panic!("unexpected second dispatch"));
    fixture
        .open(Ports::managed(fixture.root.clone(), fallback).with_snapshot_read(grant))
        .await
}

fn failed(f: &Fixture) {
    assert_eq!(f.phase(), "verify");
    assert_eq!(f.get("SELECT state FROM verify_runs"), "failed");
    assert_eq!(f.get("SELECT dispatch FROM verify_runs"), "dispatched");
    assert_eq!(
        f.get("SELECT error_code FROM verify_runs"),
        "evidence_incomplete"
    );
    assert_eq!(
        f.get("SELECT coalesce(verdict_json,'unset') FROM lifecycle_reviews"),
        "unset"
    );
}

#[tokio::test]
async fn optional_reader_uses_exact_commits_for_both_projects_then_expires() {
    let f = Fixture::with_base(|project, root| {
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), format!("// {project}\r\n")).unwrap();
        git(root, &["add", "src"]);
    });
    let retained = Arc::new(OnceLock::<SnapshotRead>::new());
    let saved = retained.clone();
    let tree = f.tree(P);
    let commit = git(&tree, &["rev-parse", "HEAD"]);
    fs::remove_file(f.repo(P).join("src/lib.rs")).unwrap();
    fs::write(f.repo(Q).join("tracked"), "not the implementation").unwrap();
    let service = checked(&f, move |read, _| {
        assert!(saved.set(read.clone()).is_ok());
        let tree = tree.clone();
        let commit = commit.clone();
        async move {
            // The Host rechecks cleanliness before the verdict, not as a
            // substitute for resolving a file from the captured commit.
            fs::write(tree.join("tracked"), "local edit").unwrap();
            fs::remove_file(tree.join("src/lib.rs")).unwrap();
            let unchanged = read(P.into(), "src/lib.rs".into()).await.unwrap();
            assert!(unchanged.contains(&format!("project_id={P} path=src/lib.rs")));
            assert!(unchanged.contains(&format!("commit={commit}")));
            assert!(unchanged.ends_with(&format!("\n// {P}\r\n")));
            let api = read(P.into(), "tracked".into()).await.unwrap();
            let app = read(Q.into(), "tracked".into()).await.unwrap();
            assert!(api.ends_with("\nintegrated api\n"));
            assert!(app.contains(&format!("project_id={Q} path=tracked")));
            assert!(app.ends_with("\nintegrated app\n"));
            assert!(!api.contains("local edit") && !app.contains("not the implementation"));
            git(&tree, &["restore", "--", "tracked", "src/lib.rs"]);
        }
    })
    .await;
    tick(&service).await;
    assert_eq!(f.phase(), "in_review");
    assert!(
        !f.get("SELECT partial_text FROM verify_runs")
            .contains("lib.rs")
    );
    assert!(
        !f.get("SELECT input_json FROM lifecycle_reviews")
            .contains("lib.rs")
    );
    let read = retained.get().unwrap();
    assert_eq!(
        read(P.into(), "tracked".into()).await,
        Err("review_read_revoked")
    );
}

#[tokio::test]
async fn a_successful_read_does_not_waive_the_post_review_pin_check() {
    let f = Fixture::new();
    let tree = f.tree(P);
    let service = checked(&f, move |read, _| {
        fs::write(tree.join("tracked"), "manual edit").unwrap();
        async move {
            let answer = read(P.into(), "tracked".into()).await.unwrap();
            assert!(answer.ends_with("\nintegrated api\n"));
        }
    })
    .await;
    tick(&service).await;
    assert_eq!(f.phase(), "build");
    assert_eq!(f.get("SELECT error_code FROM verify_runs"), "stale_state");
    assert_eq!(
        f.get("SELECT coalesce(verdict_json,'unset') FROM lifecycle_reviews"),
        "unset"
    );
}

#[tokio::test]
async fn unknown_project_unsafe_path_and_worktree_only_file_never_substitute_evidence() {
    let f = Fixture::new();
    fs::write(f.repo(P).join("only-local"), "not committed").unwrap();
    let service = checked(&f, |read, _| async move {
        assert_eq!(
            read(id(), "tracked".into()).await,
            Err("review_read_denied")
        );
        for path in [
            "../tracked",
            "/tracked",
            "a//b",
            "HEAD:tracked",
            "src/.ENV.local",
            "nested/Credentials.json",
        ] {
            assert_eq!(read(P.into(), path.into()).await, Err("review_read_denied"));
        }
        assert_eq!(
            read(P.into(), "only-local".into()).await,
            Err("review_file_unavailable")
        );
    })
    .await;
    tick(&service).await;
    failed(&f);
}

#[tokio::test]
async fn only_regular_bounded_utf8_blobs_are_disclosed() {
    let f = Fixture::with_base(|_, root| {
        symlink("tracked", root.join("link")).unwrap();
        fs::create_dir(root.join("dir")).unwrap();
        fs::write(root.join("dir/nul"), b"abc\0").unwrap();
        fs::write(root.join("bad"), [0xff]).unwrap();
        fs::write(root.join("large"), vec![b'a'; 16 * 1024 + 1]).unwrap();
        fs::write(root.join("unsafe"), "authorization: fixture").unwrap();
        git(root, &["add", "."]);
        let tree = git(root, &["write-tree"]);
        let nested = git(root, &["commit-tree", &tree, "-m", "fixture"]);
        git(
            root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{nested},module"),
            ],
        );
    });
    let service = checked(&f, |read, _| async move {
        for (path, error) in [
            ("link", "review_file_not_regular"),
            ("module", "review_file_not_regular"),
            ("dir", "review_file_not_regular"),
            ("dir/nul", "review_file_invalid_text"),
            ("bad", "review_file_invalid_text"),
            ("large", "review_file_too_large"),
            ("unsafe", "review_file_invalid_text"),
        ] {
            assert_eq!(read(P.into(), path.into()).await, Err(error), "{path}");
        }
        assert!(read(P.into(), "module/tracked".into()).await.is_err());
    })
    .await;
    tick(&service).await;
    failed(&f);
}

#[tokio::test]
async fn reads_share_one_atomic_budget_and_abandoned_futures_block_a_pass() {
    let f = Fixture::with_base(|_, root| {
        fs::write(root.join("limit"), vec![b'a'; 16 * 1024]).unwrap();
        git(root, &["add", "limit"]);
    });
    let service = checked(&f, |read, _| async move {
        let results = tokio::join!(
            read(P.into(), "limit".into()),
            read(Q.into(), "limit".into()),
            read(P.into(), "limit".into()),
        );
        let mut ok = 0;
        for result in [results.0, results.1, results.2] {
            match result {
                Ok(text) => {
                    assert_eq!(text.split_once('\n').unwrap().1.len(), 16 * 1024);
                    ok += 1;
                }
                Err(code) => assert_eq!(code, "review_read_budget"),
            }
        }
        assert_eq!(ok, 2);
    })
    .await;
    tick(&service).await;
    failed(&f);

    let f = Fixture::new();
    let service = checked(&f, |read, _| async move {
        for _ in 0..8 {
            drop(read(P.into(), "tracked".into()));
        }
        assert_eq!(
            read(Q.into(), "tracked".into()).await,
            Err("review_read_budget")
        );
    })
    .await;
    tick(&service).await;
    failed(&f);

    let f = Fixture::new();
    let service = checked(&f, |read, _| async move {
        drop(read(P.into(), "tracked".into()));
    })
    .await;
    tick(&service).await;
    failed(&f);
}

#[tokio::test]
async fn stale_claim_or_replaced_repository_revokes_access_before_delivery() {
    let f = Fixture::new();
    let root = f.repo(P);
    let other = f.repo(Q);
    let service = checked(&f, move |read, _| {
        let root = root.clone();
        let other = other.clone();
        async move {
            let held = root.with_extension("held");
            fs::rename(&root, &held).unwrap();
            fs::rename(&other, &root).unwrap();
            let result = read(P.into(), "tracked".into()).await;
            fs::rename(&root, &other).unwrap();
            fs::rename(&held, &root).unwrap();
            assert_eq!(result, Err("review_file_unavailable"));
        }
    })
    .await;
    tick(&service).await;
    failed(&f);

    let f = Fixture::new();
    let db = f.root.join("host.sqlite3");
    let service = checked(&f, move |read, _| {
        let db = db.clone();
        async move {
            let mut conn = super::fixtures::connect_db(&db).await;
            sqlx::query("UPDATE lifecycle_state SET resume_required=1,version=version+1")
                .execute(&mut conn)
                .await
                .unwrap();
            conn.close().await.unwrap();
            assert_eq!(
                read(P.into(), "tracked".into()).await,
                Err("review_read_revoked")
            );
        }
    })
    .await;
    tick(&service).await;
    assert_eq!(f.get("SELECT state FROM verify_runs"), "interrupted");
}

#[tokio::test]
async fn shutdown_revokes_reads_before_reaping_and_cannot_publish() {
    let f = Fixture::new();
    let (shutdown, stop) = watch::channel(false);
    let service = checked(&f, move |read, mut cancel| {
        shutdown.send_replace(true);
        async move {
            cancel.changed().await.unwrap();
            assert_eq!(
                read(P.into(), "tracked".into()).await,
                Err("review_read_revoked")
            );
        }
    })
    .await;
    service.tick(M, &stop).await.unwrap();
    assert_eq!(f.get("SELECT state FROM verify_runs"), "interrupted");
    assert_eq!(
        f.get("SELECT coalesce(verdict_json,'unset') FROM lifecycle_reviews"),
        "unset"
    );
}

#[tokio::test]
async fn unsupported_negotiation_without_a_read_preserves_the_inline_review() {
    let f = Fixture::new();
    let service = checked(&f, |_, _| async {}).await;
    tick(&service).await;
    assert_eq!(f.phase(), "in_review");
}
