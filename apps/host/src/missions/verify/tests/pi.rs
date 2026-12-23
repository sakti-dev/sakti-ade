//! Exercise the actual managed launcher, no-tools wrapper, framed ACP reader,
//! Verify queue, adapter and durable transcript with synthetic executables.
use super::{DispatchState, Fixture, Ports, ReviewVerdict, RunErrorCode, RunEvent, RunFailure};
use super::{fs, json, tick};
use crate::harnesses;
use std::{env, path::PathBuf, process::Command, sync::Arc, time::Duration};

const PEER: &[u8] = include_bytes!("../../../harnesses/providers/pi/tests/verify.py");
const FOOTER: &str = "\n\n— Kei Inference · @KeiInferenceBot";

async fn bind(f: &Fixture, model: &str) {
    f.sql(include_str!(
        "../../../../tests/fixtures/schema/agent-roles.sql"
    ));
    let selection = json!({"configuration":{"agent_id":"pi","model":model,"options":{}},
                           "profile_id":null});
    let mut db = f.db().await;
    reylo::sqlx::query("INSERT INTO agent_role_preferences VALUES('verify',?)")
        .bind(selection.to_string())
        .execute(&mut db)
        .await
        .unwrap();
}

#[tokio::test]
async fn non_json_partial_timeout_stays_dispatched_and_never_publishes() {
    // Inject the typed transport deadline; do not sleep through 45/180 seconds.
    let f = Fixture::new();
    bind(&f, "kei/glm-5.3-flash").await;
    let service = f
        .open(Ports::managed(
            f.root.clone(),
            Arc::new(|_, tx, _| {
                Box::pin(async move {
                    tx.send(RunEvent::TextDelta("Partial analysis...".into()))
                        .await
                        .unwrap();
                    Err(RunFailure {
                        code: RunErrorCode::Timeout,
                        dispatch: DispatchState::Dispatched,
                    })
                })
            }),
        ))
        .await;
    tick(&service).await;
    assert_eq!(
        f.get("SELECT error_code FROM verify_runs"),
        "harness_timeout"
    );
    assert_eq!(f.get("SELECT dispatch FROM verify_runs"), "dispatched");
    assert_eq!(f.phase(), "verify");
    assert_eq!(
        f.get("SELECT CAST(count(verdict_json) AS TEXT) FROM lifecycle_reviews"),
        "0"
    );
}

#[test]
fn isolated_pi_verify() {
    let module = module_path!().split_once("::").unwrap().1;
    let status = Command::new("python3")
        .args(["-I", "-B"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/harnesses/providers/pi/tests/verify.py"
        ))
        .arg("launch")
        .arg(env::current_exe().unwrap())
        .arg(format!("{module}::pi_review_child"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
#[ignore = "isolated_pi_verify supplies a private PATH and configured Pi executable"]
async fn pi_review_child() {
    let bin = PathBuf::from(env::var_os("SAKTI_REVIEW_PEER").unwrap());
    assert_eq!(bin, env::current_dir().unwrap());
    assert_eq!(fs::read(bin.join("node")).unwrap(), PEER);
    for (case, expected) in [
        ("exact", "passed"),
        ("foreign", "invalid_response"),
        ("extra", "invalid_response"),
        ("cut", "invalid_response"),
        ("unsafe", "invalid_response"),
        ("schema", "invalid_response"),
        ("drift", "unsupported_configuration"),
        ("over", "reply_too_large"),
    ] {
        let f = Fixture::new();
        let model = if case == "foreign" {
            "other/model"
        } else {
            "kei/glm-5.3-flash"
        };
        bind(&f, model).await;
        let base = f.root.join("harnesses/pi");
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("case"), case).unwrap();
        let runtime = harnesses::open(&f.root).unwrap();
        let service = f
            .open(Ports::managed(f.root.clone(), runtime.run_port()))
            .await;
        tokio::time::timeout(Duration::from_secs(12), tick(&service))
            .await
            .unwrap();
        runtime.shutdown().await.unwrap();
        assert!(base.join("prompted").is_file(), "{case}");
        assert_eq!(f.get("SELECT dispatch FROM verify_runs"), "dispatched");
        assert_eq!(
            f.get("SELECT coalesce(error_code,state) FROM verify_runs"),
            expected,
            "{case}"
        );
        assert_eq!(f.get("SELECT CAST(count(*) AS TEXT) FROM verify_runs"), "1");
        let raw = f.get("SELECT partial_text FROM verify_runs");
        assert!(raw.len() <= 32768);
        // Reproduce invalid_response with a successful end_turn: the raw
        // text alone is not JSON. Neither a cut nor another provider qualifies.
        if matches!(case, "exact" | "foreign") {
            assert!(super::super::review::parse::<ReviewVerdict>(&raw).is_none());
            assert_eq!(
                raw.strip_suffix(FOOTER),
                Some(r#"{"verdict":"passed","summary":"Evidence checked."}"#)
            );
        }
        assert_eq!(f.phase() == "in_review", case == "exact");
    }
    fs::write(bin.join("verified"), b"ok").unwrap();
}
