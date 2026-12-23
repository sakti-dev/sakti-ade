use crate::{
    agent_toolkits_fixtures::Host,
    support::{Case, id},
};
use reylo::sqlx;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
fn install(case: &Case) {
    let e = case.0.join("onboarding-pi-peer");
    fs::write(
        &e,
        format!(
            "#!{}\n{}",
            fs::read_link(case.0.join("python3")).unwrap().display(),
            include_str!("pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(e, fs::Permissions::from_mode(0o700)).unwrap();
    let p = case.0.join(".pi/agent");
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("models.json"), json!({"providers": {"local": {"baseUrl": "http://127.0.0.1:1/v1",
        "api": "openai-completions", "apiKey": "fixture-only", "models": [{"id": "a", "name": "Fixture a"}, {"id": "b", "name": "Fixture b"}]}}}).to_string()).unwrap();
}

#[tokio::test]
async fn actual_pi_wire() {
    let case = Case::new();
    install(&case);
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    let logical = id();
    host.post("/v1/plan/turns",&json!({"request_id":logical,"text":"literal </user>","project_ids":[],
       "agent_selection":{"profile_id":null,"configuration":{"agent_id":"pi","model":"local/a","options":{}}}}),202).await;
    host.poll("/v1/plan", |s| {
        s["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["request_id"] == logical && t["status"] == "completed")
    })
    .await;
    let mut db = crate::db::connect_sqlite(&case.database(), crate::db::Policy::Delivery)
        .await
        .unwrap();
    let op = super::latest_context_operation(&mut db).await;
    super::assert_wire(&super::read_page(&host, &op).await, "pi");
    // A known pre-capture row is not an empty "recorded" turn; unknown IDs remain 404.
    for (agent, status) in [("pi", "not_recorded"), ("antigravity", "unsupported")] {
        let historical = id();
        sqlx::query(
            "INSERT INTO conversation_context_inputs(operation_id,purpose,captured_ms,selection)
             VALUES(?1,'captain',1,?2)",
        )
        .bind(&historical)
        .bind(json!({"agent_id":agent}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
        let page = host
            .get(&format!("/v1/conversation-context/{historical}/raw"))
            .await;
        assert_eq!(page["capture_status"], status);
        assert_eq!(page["events"], json!([]));
    }
    for (path, status) in [
        (format!("/v1/conversation-context/{}/raw", id()), 404),
        ("/v1/conversation-context/not-a-uuid/raw".into(), 400),
        (format!("/v1/conversation-context/{op}/raw?after=-1"), 400),
        (
            format!("/v1/conversation-context/{op}/raw?after=9007199254740992"),
            400,
        ),
    ] {
        host.request(reqwest::Method::GET, &path, &Value::Null, status)
            .await;
    }
    host.stop().await;
}
