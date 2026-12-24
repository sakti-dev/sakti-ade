//! Sanitized 0.174 envelope regression plus adversarial framing on the
//! same Wire/Client used by every production adapter. No process or login.
use super::*;

#[test]
fn retry_notice_uses_reported_counts_when_available() {
    assert_eq!(
        super::turn::retry_counts("Reconnecting... 2 / 5", 1),
        (2, Some(5))
    );
    assert_eq!(
        super::turn::retry_counts("Waiting for connection", 2),
        (3, None)
    );
    assert_eq!(
        super::turn::retry_counts("Reconnecting... 8/2", 0),
        (1, None)
    );
}

fn owner() -> Owner {
    Owner::Login {
        user: "u".into(),
        workspace: "w".into(),
    }
}

fn active(restricted: bool) -> Client {
    let mut c = Client::new(owner(), restricted);
    c.thread = Some("thread".into());
    c.authenticated = true;
    c
}

fn encode(frames: &[Value]) -> Vec<u8> {
    let mut bytes = b"  \r\n".to_vec();
    for frame in frames {
        serde_json::to_writer(&mut bytes, frame).unwrap();
        bytes.extend_from_slice(b"\r\n");
    }
    bytes
}

fn account(id: u64) -> Value {
    json!({"id":id,"result":{"requiresOpenaiAuth":true,"account":{"type":"chatgpt"},
           "userId":"u","workspaceRouting":{"chatgptAccountId":"w"}}})
}

fn start() -> Value {
    json!({"jsonrpc":"2.0","id":1,"result":{"turn":{"id":"turn","status":"inProgress"}}})
}

fn terminal(status: &str) -> Value {
    json!({"method":"turn/completed","params":{"threadId":"thread",
           "turn":{"id":"turn","status":status,"error":null}}})
}

#[tokio::test]
async fn early_thread_telemetry_does_not_bind_a_pending_open() {
    let data = encode(&[
        json!({"method":"thread/status/changed","params":{"threadId":"advisory","status":{"type":"idle"}}}),
        json!({"method":"thread/started","params":{"thread":{"id":"actual","status":{"type":"idle"}}}}),
        json!({"id":1,"result":{"thread":{"id":"actual"}}}),
    ]);
    let mut output = data.as_slice();
    let mut input = Vec::new();
    let mut io = Wire {
        input: &mut input,
        output: &mut output,
    };
    let mut client = Client::new(owner(), false);
    client
        .call(&mut io, "thread/start", json!({}))
        .await
        .unwrap();
    assert_eq!(client.thread.as_deref(), Some("actual"));
}

async fn replay(frames: &[Value], restricted: bool) -> Result<String, E> {
    let bytes = encode(frames);
    let mut output = bytes.as_slice();
    let mut input = Vec::new();
    let mut io = Wire {
        input: &mut input,
        output: &mut output,
    };
    active(restricted)
        .turn(
            &mut io,
            json!({"threadId":"thread"}),
            &mut None,
            None,
            || {},
        )
        .await
}

#[tokio::test]
async fn timestamps_and_progress_neither_interrupt_nor_authorize() {
    let routing = json!({"method":"account/updated","params":{"authMode":"chatgpt",
        "planType":"plus","reason":"workspaceRoutingReady"},"emittedAtMs":123});
    let rates =
        json!({"method":"account/rateLimits/updated","params":{"rateLimits":{}},"emittedAtMs":456});
    let tool = json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn",
        "item":{"id":"cmd","type":"commandExecution","status":"completed"}}});
    let delta = json!({"method":"item/agentMessage/delta","params":{"threadId":"thread",
        "turnId":"turn","itemId":"m","delta":"ACK"}});
    let mut frames = vec![
        routing.clone(),
        rates.clone(),
        start(),
        tool,
        routing,
        rates,
        json!({"method":"account/rateLimits/updated","newMeta":1,"params":{"newFormat":true}}),
        json!({"method":"future/metric","params":{"status":"completed"}}),
        delta,
        terminal("completed"),
        account(2),
    ];
    assert_eq!(replay(&frames, false).await.unwrap(), "ACK");
    assert_eq!(replay(&frames, true).await, Err(E::PolicyUnsupported));
    frames.remove(3);
    assert_eq!(replay(&frames, true).await.unwrap(), "ACK");
    frames[9]["result"]["userId"] = json!("different");
    assert_eq!(replay(&frames, false).await, Err(E::AuthRequired));
}

#[tokio::test]
async fn request_ids_do_not_satisfy_client_calls_and_never_authorize() {
    for (id, method, error) in [
        (
            json!(1),
            "item/commandExecution/requestApproval",
            E::PolicyUnsupported,
        ),
        (json!("abc"), "item/tool/call", E::PolicyUnsupported),
        (
            json!(1),
            "account/chatgptAuthTokens/refresh",
            E::AuthRequired,
        ),
        (json!("r"), "unknown/request", E::PolicyUnsupported),
    ] {
        let data = encode(&[json!({"method":method,"id":id,"params":{"body":"private"}})]);
        let mut output = data.as_slice();
        let mut input = Vec::new();
        let mut io = Wire {
            input: &mut input,
            output: &mut output,
        };
        let mut client = Client::new(owner(), true);
        assert_eq!(
            client.call(&mut io, "initialize", json!({})).await,
            Err(error)
        );
        let lines = std::str::from_utf8(&input).unwrap();
        assert!(!lines.contains("private"));
        assert_eq!(lines.lines().count(), 2);
        let denial: Value = serde_json::from_str(lines.lines().nth(1).unwrap()).unwrap();
        assert_eq!(denial["id"], id);
        assert!(
            denial["result"]["decision"] == "decline"
                || denial["result"]["success"] == false
                || denial["error"]["code"] == -32601
        );
    }
}

#[tokio::test]
async fn ambiguous_or_oversize_frames_cannot_advance() {
    for text in [
        r#"{"id":1,"id":1,"result":{}}"#,
        r#"{"method":"notice","method":"other"}"#,
        r#"{"id":1,"result":{"turn":{"id":"a","id":"b"}}}"#,
        r#"{"id":1,"result":{},"error":{}}"#,
        r#"{"method":"notice","id":null}"#,
        r#"{"method":"notice","result":{}}"#,
        r#"{"jsonrpc":"1.0","method":"notice"}"#,
        r#"{"result":{}}"#,
        r#"{"id":1}"#,
        "{",
        &" ".repeat(4 * 1024 * 1024 + 1),
    ] {
        let line = format!("{text}\n");
        let mut output = line.as_bytes();
        let mut input = Vec::new();
        let mut io = Wire {
            input: &mut input,
            output: &mut output,
        };
        assert!(matches!(
            active(false).next(&mut io).await,
            Err(E::Protocol)
        ));
    }
}

#[tokio::test]
async fn exact_lifecycle_and_typed_outcomes() {
    let done = terminal("completed");
    for frames in [
        vec![start(), start()],
        vec![start(), done.clone(), terminal("failed")],
        vec![start(), done.clone(), account(2), done.clone()],
        vec![
            start(),
            json!({"method":"turn/completed","params":{"threadId":"thread",
            "turn":{"status":"completed"}}}),
        ],
        vec![
            start(),
            json!({"method":"turn/completed","params":{"threadId":"other",
            "turn":{"id":"turn","status":"completed"}}}),
        ],
        vec![
            start(),
            json!({"method":"turn/completed","params":{"threadId":"thread",
            "turn":{"id":"other","status":"completed"}}}),
        ],
        vec![json!({"id":2,"result":{}})],
        vec![done.clone()],
        vec![start()],
    ] {
        assert_eq!(replay(&frames, false).await, Err(E::Protocol));
    }
    assert_eq!(
        replay(&[start(), terminal("interrupted")], false).await,
        Err(E::Cancelled)
    );
    assert_eq!(
        replay(&[start(), terminal("failed")], false).await,
        Err(E::ProviderFailed)
    );
    assert_eq!(
        replay(
            &[
                start(),
                json!({"method":"turn/completed","params":{"threadId":"thread",
                    "turn":{"id":"turn","status":"failed","error":{"message":"upstream failure"}}}})
            ],
            false
        )
        .await,
        Err(E::ProviderFailed)
    );
    assert_eq!(
        replay(
            &[
                start(),
                json!({"method":"turn/completed","params":{"threadId":"thread",
                    "turn":{"id":"turn","status":"failed","error":{"message":"cap","codexErrorInfo":"modelCap"}}}})
            ],
            false
        )
        .await,
        Err(E::UnsupportedConfiguration)
    );
    assert_eq!(
        replay(
            &[
                start(),
                json!({"method":"turn/completed","params":{"threadId":"thread",
                    "turn":{"id":"turn","status":"failed","error":{"message":"auth","codexErrorInfo":"unauthorized"}}}})
            ],
            false
        )
        .await,
        Err(E::AuthRequired)
    );
    assert_eq!(
        replay(
            &[
                start(),
                json!({"method":"turn/completed","params":{"threadId":"thread",
                    "turn":{"id":"turn","status":"failed","error":123}}})
            ],
            false
        )
        .await,
        Err(E::Protocol)
    );
    let mut error = json!({"method":"error","params":{"threadId":"thread","turnId":"turn",
        "error":{"message":"progress"},"willRetry":true}});
    assert!(
        replay(&[start(), error.clone(), done, account(2)], false)
            .await
            .is_ok()
    );
    let mut terminal_err = error.clone();
    terminal_err["params"]["willRetry"] = json!(false);
    assert_eq!(
        replay(&[start(), terminal_err], false).await,
        Err(E::ProviderFailed)
    );
    let mut malformed_err = error.clone();
    malformed_err["params"]["error"] = json!("not-an-object");
    assert_eq!(
        replay(&[start(), malformed_err], false).await,
        Err(E::Protocol)
    );
    error["params"]["error"]["codexErrorInfo"] = json!("unauthorized");
    assert_eq!(replay(&[start(), error], false).await, Err(E::AuthRequired));
}

#[test]
fn role_config_requires_layer_proof_only_for_tools_v2_omissions() {
    let expected = json!({
        "approval_policy": "never",
        "sandbox_mode": "read-only",
        "web_search": "disabled",
        "features": {"shell_tool": false, "hooks": false, "plugins": false},
        "mcp_servers": {},
        "tools": {
            "update_plan": {"enabled": false},
            "experimental_request_user_input": {"enabled": false}
        }
    });
    let session = json!({"type": "sessionFlags"});
    let base = json!({
        "config": {
            "approval_policy": "never",
            "sandbox_mode": "read-only",
            "web_search": "disabled",
            "features": {"shell_tool": false, "hooks": false, "plugins": false},
            "mcp_servers": {},
            "tools": {"web_search": null}
        },
        "origins": {
            "tools.update_plan.enabled": {"name": session, "version": "sha256:abc"},
            "tools.experimental_request_user_input.enabled": {"name": session, "version": "sha256:abc"}
        },
        "layers": [{
            "name": session,
            "version": "sha256:abc",
            "config": {
                "tools": {
                    "update_plan": {"enabled": false},
                    "experimental_request_user_input": {"enabled": false}
                }
            }
        }]
    });
    assert!(role_config(&base, &expected));

    // Missing origins or layers fails closed.
    let mut no_layers = base.clone();
    no_layers["layers"] = json!([]);
    assert!(!role_config(&no_layers, &expected));

    // Higher-precedence enabled layer overriding a tool gate fails closed.
    let mut overridden = base.clone();
    overridden["layers"].as_array_mut().unwrap().insert(
        0,
        json!({
            "name": {"type": "legacyManagedConfigTomlFromFile", "file": "/etc/codex/managed.toml"},
            "version": "sha256:managed",
            "config": {"tools": {"update_plan": {"enabled": true}}}
        }),
    );
    assert!(!role_config(&overridden, &expected));

    // Omission of any non-ToolsV2 key still fails closed even if present in layers.
    let mut missing_feature = base.clone();
    missing_feature["config"]["features"]
        .as_object_mut()
        .unwrap()
        .remove("shell_tool");
    missing_feature["layers"][0]["config"]["features"] = json!({"shell_tool": false});
    assert!(!role_config(&missing_feature, &expected));

    let client = active(true);
    let bwrap = json!({
        "method": "configWarning",
        "params": {
            "summary": "Codex could not find bubblewrap on PATH. Codex will use the bundled bubblewrap in the meantime.",
            "details": null
        }
    });
    assert!(client.idle(&bwrap).is_ok());
    let unrecognized = json!({
        "method": "configWarning",
        "params": {
            "summary": "Codex is ignoring 1 unrecognized configuration setting.",
            "details": null
        }
    });
    assert_eq!(client.idle(&unrecognized), Err(E::PolicyUnsupported));
}

#[tokio::test]
async fn cancelled_call_cannot_reuse_its_slot_or_consume_a_late_reply() {
    let mut c = active(false);
    let mut input = Vec::new();
    let (_server, read) = tokio::io::duplex(128);
    let mut output = tokio::io::BufReader::new(read);
    let mut io = Wire {
        input: &mut input,
        output: &mut output,
    };
    assert!(
        timeout(
            Duration::from_millis(10),
            c.call(&mut io, "account/read", json!({}))
        )
        .await
        .is_err()
    );
    assert_eq!(c.pending, Some(1));
    let late = encode(&[account(1)]);
    let mut output = late.as_slice();
    let mut io = Wire {
        input: &mut input,
        output: &mut output,
    };
    assert_eq!(
        c.call(&mut io, "account/read", json!({})).await,
        Err(E::Protocol)
    );
    assert_eq!(output.len(), late.len());
}

#[tokio::test]
async fn blocked_resume_never_tries_to_create_or_unarchive() {
    for msg in [
        "thread archived",
        "thread closing",
        "thread active writer",
        "thread not found",
    ] {
        let data = encode(&[json!({"id":1,"error":{"code":-32602,"message":msg}})]);
        let mut output = data.as_slice();
        let mut input = Vec::new();
        let mut io = Wire {
            input: &mut input,
            output: &mut output,
        };
        let mut c = Client::new(owner(), false);
        c.authenticated = true;
        assert_eq!(
            c.open(&mut io, json!({"threadId":"thread"}), true, false)
                .await,
            Err(E::PolicyUnsupported)
        );
        let sent = std::str::from_utf8(&input).unwrap();
        assert!(sent.contains("thread/resume") && sent.lines().count() == 1);
    }
    for rows in [json!([]), json!([{"id":"old","status":"inProgress"}])] {
        let data = encode(&[json!({"id":1,"result":{"data":rows}})]);
        let mut output = data.as_slice();
        let mut input = Vec::new();
        let mut io = Wire {
            input: &mut input,
            output: &mut output,
        };
        assert_eq!(
            active(false).history(&mut io, "thread").await,
            Err(E::PolicyUnsupported)
        );
    }
}

#[tokio::test]
async fn sparse_pre_ack_metadata_and_owner_drift_are_distinct() {
    let bytes = encode(&[
        json!({"method":"account/updated","params":{"authMode":"chatgpt",
            "planType":"plus","reason":"workspaceRoutingReady"},"emittedAtMs":123}),
        json!({"method":"account/rateLimits/updated","params":{"rateLimits":{}},"emittedAtMs":456}),
        json!({"method":"account/updated","params":{"authMode":"chatgpt",
            "reason":"workspaceRoutingReady","userId":"different"}}),
    ]);
    let mut input = Vec::new();
    let mut output = bytes.as_slice();
    let mut io = Wire {
        input: &mut input,
        output: &mut output,
    };
    let mut c = active(false);
    c.before_dispatch(&mut io).await.unwrap();
    c.before_dispatch(&mut io).await.unwrap();
    assert_eq!(c.before_dispatch(&mut io).await, Err(E::AuthRequired));
    assert!(input.is_empty());
}

#[tokio::test]
async fn pagination_cannot_repeat_or_silently_truncate() {
    let bytes = encode(&[
        json!({"id":1,"result":{"codexHome":"/private","userAgent":"codex/0.174.0 (fixture)",
               "platformFamily":"unix","platformOs":"linux"}}),
        account(2),
        json!({"id":3,"result":{"data":[{"id":"first","hidden":false}],"nextCursor":"same"}}),
        json!({"id":4,"result":{"data":[{"id":"second","hidden":false}],"nextCursor":"same"}}),
    ]);
    let mut input = Vec::new();
    let mut output = bytes.as_slice();
    let mut io = Wire {
        input: &mut input,
        output: &mut output,
    };
    let mut client = Client::new(owner(), true);
    assert_eq!(
        client.initialize(&mut io, Path::new("/private")).await,
        Err(E::Protocol)
    );
    assert_eq!(client.models().len(), 2);
}

#[tokio::test]
async fn context_usage_is_numeric_and_belongs_to_the_active_turn() {
    let notice = |id: &str, total: u64| {
        json!({"method":"thread/tokenUsage/updated","params":{
            "threadId":"thread","turnId":id,"tokenUsage":{
                "last":{"inputTokens":10,"totalTokens":total,"unrelated":"private"},
                "modelContextWindow":200000
            }
        }})
    };
    let data = encode(&[
        start(),
        notice("turn", 14),
        notice("other", 37),
        terminal("completed"),
        account(2),
    ]);
    let mut output = data.as_slice();
    let mut input = Vec::new();
    let mut client = active(false);
    client
        .turn(
            &mut Wire {
                input: &mut input,
                output: &mut output,
            },
            json!({"threadId":"thread"}),
            &mut None,
            None,
            || {},
        )
        .await
        .unwrap();
    assert_eq!(
        client.usage,
        Some(json!({
            "source":"codex","last":{"inputTokens":10,"totalTokens":14},
            "total":null,"context_limit":200000
        }))
    );
}
