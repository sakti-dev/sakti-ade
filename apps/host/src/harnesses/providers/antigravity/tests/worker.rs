#[allow(dead_code, reason = "Standalone tests mount selected Host modules")]
#[path = "../../../../db/shared.rs"]
mod db;
use harnesses::{Peer, catalog};
use sakti_runtime_contract::{DispatchState as D, RunErrorCode as E};
use worker_runtime_contract::Enforcement;

const AGENT: &str = "antigravity";

#[tokio::test]
async fn one_turn_after_policy_verification() {
    let p = Peer::new("ok").await;
    p.provision_saved_key().await;
    p.success(Enforcement::NativeWithHostBridge).await;
    assert_eq!(p.calls("session/prompt"), 1);
    assert_eq!(p.calls("allow_once"), 1);
    assert_eq!(p.calls("turn/start"), 0);
}

#[tokio::test]
async fn deny_interactions_ambiguous_and_external_choices() {
    for case in [
        "choice",
        "auth_request",
        "mcp",
        "external",
        "unknown_tool",
        "other_session",
        "other_turn",
        "always",
        "duplicate",
        "warning",
        "stale",
        "untyped",
        "late",
        "mode_changed",
        "early",
        "repeat",
    ] {
        let p = Peer::new(case).await;
        let outcome = p.drive(p.run.clone(), "normal").await;
        assert_eq!(
            p.calls("allow_once"),
            usize::from(case == "repeat"),
            "{case}"
        );
        if case != "late" {
            let failure = outcome.result.unwrap_err();
            assert_eq!(
                failure.dispatch,
                if case == "early" {
                    D::NotDispatched
                } else {
                    D::Dispatched
                }
            );
        }
    }
}

#[tokio::test]
async fn no_launch_flag_or_missing_mode_echo_is_authority() {
    for case in ["narrow", "missing_policy", "duplicate_mode", "wrong_server"] {
        Peer::new(case)
            .await
            .reject(E::PolicyUnsupported, D::NotDispatched)
            .await;
    }
}

#[tokio::test]
async fn unoffered_model_or_level_is_not_a_policy_or_login_failure() {
    for case in [
        "unoffered",
        "unoffered_level",
        "wrong_model",
        "wrong_option",
    ] {
        Peer::new(case)
            .await
            .reject(E::UnsupportedConfiguration, D::NotDispatched)
            .await;
    }
    Peer::new("auth")
        .await
        .reject(E::AuthRequired, D::NotDispatched)
        .await;
}
