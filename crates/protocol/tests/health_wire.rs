use sakti_protocol::HealthResponse;

#[test]
fn health_wire_format_is_stable() {
    let expected = serde_json::json!({"protocol_version": 1, "status": "ok"});
    let ready = HealthResponse::ready();
    assert_eq!(serde_json::to_value(ready).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<HealthResponse>(expected).unwrap(),
        ready
    );
}
