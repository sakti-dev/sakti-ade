//! Standalone codex Worker at the actual port boundary.
#![allow(dead_code, unused_imports)]
#[path = "../src/worker_execution/codex/mod.rs"]
mod adapter;
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
#[path = "worker_full_access_fixtures/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
mod mission_diff_fixtures;
#[path = "../src/missions/diffs/mod.rs"]
mod mission_diffs;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
mod worker_credential_fixtures;
#[path = "../src/worker_credentials/mod.rs"]
mod worker_credentials;
#[path = "../src/worker_execution/mod.rs"]
mod worker_execution;
mod worker_execution_fixtures;
#[path = "../src/worker_runtime_contract.rs"]
mod worker_runtime_contract;

use builds::db;
use harnesses::{Peer, catalog_view};
use sakti_runtime_contract::{DispatchState as D, RunErrorCode as E};
use worker_runtime_contract::Enforcement;

const AGENT: &str = "codex";

#[tokio::test]
async fn one_turn_after_policy_verification() {
    let p = Peer::new("ok");
    p.provision_saved_key().await;
    p.success(Enforcement::Native).await;
    assert_eq!(p.calls("turn/start"), 1);
    assert_eq!(p.calls("thread/start"), 1);
    assert_eq!(p.calls("model/list"), 2);
    assert_eq!(p.calls("session/prompt"), 0);
}

#[tokio::test]
async fn reports_worktree_links_without_publishing_the_host_path() {
    let peer = Peer::new("worktree_path");
    let result = peer.drive(peer.run.clone(), "normal").await;
    result.result.unwrap();
    assert_eq!(result.text, "Updated ./status.txt");
    assert_eq!(result.dispatches, 1);
}

#[tokio::test]
async fn incomplete_native_package_is_not_a_managed_worker() {
    let p = Peer::new("ok");
    p.drop_native_and_reseal();
    p.reject(E::Unavailable, D::NotDispatched).await;
    assert!(!p.launched());
}

#[tokio::test]
async fn never_infer_full_access_from_the_requested_sandbox() {
    Peer::new("unoffered")
        .reject(E::UnsupportedConfiguration, D::NotDispatched)
        .await;
    for case in ["narrow", "wrong_reviewer", "missing_policy", "wrong_home"] {
        Peer::new(case)
            .reject(E::PolicyUnsupported, D::NotDispatched)
            .await;
    }
    for case in ["foreign_turn", "foreign_thread", "wrong_response"] {
        Peer::new(case).reject(E::Protocol, D::Dispatched).await;
    }
    for case in ["terminal_error", "failed"] {
        Peer::new(case)
            .reject(E::ProviderFailed, D::Dispatched)
            .await;
    }
}

#[tokio::test]
async fn sparse_account_metadata_can_race_turn_reply_but_never_retries() {
    let peer = Peer::new("rates_notice");
    peer.success(Enforcement::Native).await;
    assert_eq!(peer.calls("turn/start"), 1);
    for case in ["rates_thread", "rates_malformed", "retry"] {
        let peer = Peer::new(case);
        peer.success(Enforcement::Native).await;
        assert_eq!(peer.calls("turn/start"), 1);
    }
    for (case, code) in [
        ("rates_request", E::PolicyUnsupported),
        ("rates_error", E::Protocol),
        ("approval", E::PolicyUnsupported),
        ("dynamic", E::PolicyUnsupported),
        ("unknown", E::PolicyUnsupported),
        ("refresh", E::AuthRequired),
        ("interrupted", E::Cancelled),
    ] {
        let peer = Peer::new(case);
        peer.reject(code, D::Dispatched).await;
        assert_eq!(peer.calls("turn/start"), 1);
    }
}
