//! Standalone router + durable journal with real Git and child-process crash boundaries.
#[allow(
    dead_code,
    unused_imports,
    reason = "Production Build Git helpers, not its service"
)]
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[allow(dead_code, reason = "Frozen contract includes other services")]
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/merge/mod.rs"]
mod mission_merge;
mod mission_merge_fixtures;

use std::{fs, path::PathBuf};

use mission_merge_fixtures::{Fixture, git};
use serde_json::{Value, json};
use uuid::Uuid;

#[tokio::test]
async fn strict_commands_replay_and_complete_both_checkouts() {
    assert!(mission_merge::SCHEMA.contains("mission_merge_operations"));
    for variant in ["plain", "diverged", "detached"] {
        let f = Fixture::new(variant);
        let h = f.server("accept").await;
        assert_eq!(h.get().await["state"], "awaiting_approval");
        let mut invalid = f.command();
        invalid["target_commit"] = json!("anything");
        h.post("", &invalid, 400).await;
        let mut missing = f.command();
        missing["review_id"] = json!(Uuid::new_v4().to_string());
        assert_eq!(h.post("", &missing, 404).await["code"], "review_not_found");
        missing = f.command();
        missing["project_id"] = json!(Uuid::new_v4().to_string());
        assert_eq!(
            h.post("/repair", &missing, 404).await["code"],
            "project_not_found"
        );
        let op = f.command();
        let other = f.command();
        let (_, _) = tokio::join!(
            async {
                h.post("", &op, 202).await;
                h.post("", &op, 200).await;
            },
            async {
                while h.get().await["operation_id"].is_null() {
                    tokio::task::yield_now().await;
                }
                h.post("", &other, 409).await;
            }
        );
        let result = h.settled().await;
        assert_eq!(result["state"], "done", "{result}");
        for i in 0..2 {
            assert_eq!(result["projects"][i]["merged_commit"], f.head(i));
            assert_eq!(git(&f.repo(i), &["status", "--porcelain"]), "");
        }
        if variant == "diverged" {
            assert_eq!(
                fs::read_to_string(f.repo(1).join("independent")).unwrap(),
                "target\n"
            );
        }
        if variant == "detached" {
            assert_eq!(
                git(&f.repo(0), &["rev-parse", "HEAD"]),
                f.input.projects[0].target_commit
            );
        }
        assert_eq!(f.count(), 2);
        assert_eq!(f.phase(), "done");
        h.post("", &op, 200).await;
        let mut changed = op.clone();
        changed["review_id"] = json!(Uuid::new_v4().to_string());
        assert_eq!(
            h.post("", &changed, 409).await["code"],
            "idempotency_conflict"
        );
        h.stop().await;
    }
}

#[tokio::test]
async fn stale_target_and_invalid_authority_cannot_write() {
    let f = Fixture::new("moved");
    let h = f.server("accept").await;
    for (block, release) in [
        (
            "UPDATE lifecycle_state SET phase='verify'",
            "UPDATE lifecycle_state SET phase='in_review'",
        ),
        (
            "UPDATE lifecycle_state SET resume_required=1",
            "UPDATE lifecycle_state SET resume_required=0",
        ),
        (
            "UPDATE mission_delivery_gate SET approved_revision=NULL",
            "UPDATE mission_delivery_gate SET approved_revision=1",
        ),
    ] {
        f.db().execute_batch(block).unwrap();
        h.post("", &f.command(), 409).await;
        f.db().execute_batch(release).unwrap();
    }
    h.post("", &f.command(), 202).await;
    let view = h.settled().await;
    assert_eq!(view["state"], "waiting");
    assert_eq!(view["review_id"], Value::Null);
    assert_eq!(f.phase(), "build");
    assert_eq!(f.count(), 0);
    assert_eq!(f.head(0), f.input.projects[0].target_commit);
    assert_eq!(f.head(1), f.cases["moved_unmerged_target"]);
    h.stop().await;
}

#[tokio::test]
async fn checkout_obstructions_and_identity_changes_leave_user_files_alone() {
    for variant in ["dirty", "staged", "untracked", "identity", "other"] {
        let f = Fixture::new("plain");
        let root = f.repo(1);
        let path = root.join(if variant == "untracked" {
            "private"
        } else {
            "data.json"
        });
        match variant {
            "identity" => {
                fs::rename(&root, f.root.join("original")).unwrap();
                fs::create_dir(&root).unwrap();
                fs::write(&path, "replacement").unwrap();
            }
            "other" => {
                git(&root, &["switch", "--detach", "-q"]);
                git(
                    &root,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        f.root.join("other").to_str().unwrap(),
                        "main",
                    ],
                );
            }
            _ => {
                fs::write(&path, "mine").unwrap();
                if variant == "staged" {
                    git(&root, &["add", "data.json"]);
                }
            }
        }
        let before = fs::read(&path).unwrap();
        let h = f.server("accept").await;
        h.post("", &f.command(), 202).await;
        assert_eq!(h.settled().await["state"], "needs_attention");
        assert_eq!(before, fs::read(&path).unwrap());
        assert_eq!(f.count(), 0);
        assert_eq!(f.head(0), f.input.projects[0].target_commit);
        h.stop().await;
    }
}

#[tokio::test]
async fn conflict_requires_independent_proof_then_separate_approval() {
    for (variant, mode) in [
        ("same", "accept"),
        ("same", "forged"),
        ("different", "accept"),
        ("different", "decline"),
    ] {
        let f = Fixture::new(variant);
        let h = f.server(mode).await;
        h.post("", &f.command(), 202).await;
        let failed = h.settled().await;
        assert_eq!(failed["projects"][0]["state"], "merged");
        assert_eq!(failed["projects"][1]["state"], "conflict");
        assert_eq!(f.head(0), f.cases["merged_api_result"]);
        h.post("", &f.command(), 409).await;
        let mut op = f.command();
        op["project_id"] = json!(f.input.projects[0].project_id);
        h.post("/repair", &op, 409).await;
        op["project_id"] = json!(f.input.projects[1].project_id);
        h.post("/repair", &op, 202).await;
        h.post("/repair", &op, 200).await;
        let view = h.settled().await;
        assert_eq!(f.head(1), f.input.projects[1].target_commit);
        assert_eq!(f.count(), 1);
        if variant == "same" && mode == "accept" {
            assert_eq!(f.phase(), "in_review");
            assert_eq!(view["state"], "awaiting_approval");
            h.stop().await;
            let reopened = f.server("decline").await;
            reopened.post("", &f.command(), 202).await;
            assert_eq!(reopened.settled().await["state"], "done");
            assert_eq!(f.count(), 2);
            reopened.stop().await;
        } else {
            assert_eq!(f.phase(), "build");
            assert_eq!(view["projects"][0]["state"], "merged");
            h.post("", &f.command(), 409).await;
            h.stop().await;
        }
    }
}

#[tokio::test]
async fn merge_process_child() {
    let Some(root) = std::env::var_os("SAKTI_MERGE_CHILD_ROOT") else {
        return;
    };
    let cases: Value =
        serde_json::from_str(&std::env::var("SAKTI_MERGE_CHILD_CASES").unwrap()).unwrap();
    let input = serde_json::from_value(cases["passed_review"].clone()).unwrap();
    let f = Fixture {
        root: PathBuf::from(root),
        cases,
        input,
    };
    let h = f.server("accept").await;
    h.post("", &f.command(), 202).await;
    h.settled().await;
    h.stop().await;
}

#[tokio::test]
async fn restart_at_each_boundary_never_writes_the_remaining_project() {
    for stage in ["intent", "git", "receipt"] {
        let f = Fixture::new("plain");
        let barrier = f.barrier(stage).await;
        assert_eq!(f.count(), if stage == "receipt" { 1 } else { 0 });
        assert_eq!(
            f.db()
                .execute(
                    "UPDATE lifecycle_state SET phase='build',version=version+1
             WHERE phase='in_review' AND blocker IS NULL",
                    [],
                )
                .unwrap(),
            0
        );
        drop(barrier);
        for _ in 0..2 {
            let h = f.server("accept").await;
            let result = h.settled().await;
            assert_eq!(result["state"], "awaiting_approval", "{result}");
            assert_eq!(f.count(), if stage == "intent" { 0 } else { 1 });
            assert_eq!(f.head(1), f.input.projects[1].target_commit);
            h.stop().await;
        }
        let h = f.server("accept").await;
        h.post("", &f.command(), 202).await;
        assert_eq!(h.settled().await["state"], "done");
        assert_eq!(f.count(), 2);
        h.stop().await;
    }
}

#[tokio::test]
async fn later_target_drift_invalidates_review_and_preserves_confirmed_result() {
    let f = Fixture::new("plain");
    let child = f.barrier("receipt").await;
    fs::write(f.repo(1).join("data.json"), "external").unwrap();
    git(&f.repo(1), &["commit", "-qam", "external"]);
    let moved = f.head(1);
    child.release(&f.root);
    assert_eq!(f.phase(), "build");
    assert_eq!(f.count(), 1);
    assert_eq!(f.head(0), f.cases["merged_api_result"]);
    assert_eq!(f.head(1), moved);
    let mut next = f.input.clone();
    next.review_id = Uuid::new_v4().to_string();
    next.projects[0].merged_commit = Some(f.head(0));
    next.projects[0].target_commit = f.head(0);
    next.projects[1].target_commit = moved;
    let db = f.db();
    db.execute(
        "INSERT INTO lifecycle_reviews VALUES(?,?,1,?,?)",
        rusqlite::params![
            next.review_id,
            next.build.build_id,
            serde_json::to_string(&next).unwrap(),
            f.cases["pass"].to_string()
        ],
    )
    .unwrap();
    db.execute(
        "UPDATE lifecycle_state SET phase='in_review',review_id=?,version=version+1",
        [&next.review_id],
    )
    .unwrap();
    let h = f.server("accept").await;
    let mut op = f.command();
    op["review_id"] = json!(next.review_id);
    h.post("", &op, 202).await;
    assert_eq!(h.settled().await["projects"][0]["state"], "merged");
    assert_eq!(f.count(), 1);
    h.stop().await;
}

#[tokio::test]
async fn concurrent_edits_and_unwitnessed_external_fast_forward_are_not_adopted() {
    for stage in ["before", "during", "after", "external"] {
        let f = Fixture::new("plain");
        let child = f
            .barrier(match stage {
                "after" => "git",
                "during" => "prepared",
                _ => "intent",
            })
            .await;
        let path = f.repo(0).join("data.json");
        if stage == "external" {
            git(
                &f.repo(0),
                &["merge", "--ff-only", &f.input.projects[0].mission_commit],
            );
        } else {
            fs::write(&path, "concurrent").unwrap();
        }
        if matches!(stage, "before" | "during") {
            child.release(&f.root);
        } else {
            drop(child);
        }
        let h = f.server("accept").await;
        assert_eq!(h.settled().await["state"], "needs_attention");
        if stage != "before" {
            h.post("", &f.command(), 409).await;
        }
        if stage != "external" {
            assert_eq!(fs::read_to_string(path).unwrap(), "concurrent");
        }
        assert_eq!(f.count(), 0);
        assert_eq!(f.head(1), f.input.projects[1].target_commit);
        h.stop().await;
    }
}
