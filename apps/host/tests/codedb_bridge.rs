//! Same broker, Git walk, MCP transport, leases, cancellation and child
//! lifecycle as production. Only the fake indexer's executable is injected.
#[allow(dead_code, reason = "Standalone integration crate mounts the bridge")]
#[path = "../src/toolkits/codedb/mod.rs"]
mod codedb;
mod codedb_bridge_fixtures;
#[path = "../src/harnesses/providers/vibe/tests/fixtures/command.rs"]
mod command_tests;
#[path = "../src/harnesses/providers/vibe/worker/command.rs"]
mod vibe_codedb_command;

use codedb_bridge_fixtures::{Case, Client};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

fn failed(reply: &Value, code: &str) {
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with(&format!("codedb_{code}:")),
        "{reply}"
    );
    assert!(!reply.to_string().contains("PRIVATE_SENTINEL"));
}

#[tokio::test]
async fn codedb_bridge_protocol_never_delegates_scope_or_unknown_tools() {
    let f = Case::new();
    let mut client = f.connect(&f.a).await;
    client.raw(b"{bad-json\n").await;
    assert_eq!(client.read().await["error"]["code"], -32700);
    let list = client.request("tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "codedb_context",
            "codedb_explain",
            "codedb_callpath",
            "codedb_list_dir",
            "codedb_status",
            "codedb_search",
            "codedb_symbol",
            "codedb_callers",
            "codedb_outline",
            "codedb_read",
        ]
    );
    assert!(
        tools
            .iter()
            .all(|t| t["inputSchema"]["additionalProperties"] == false)
    );
    for name in names {
        let r = client.call(name, json!({"project":f.b})).await;
        assert_eq!(r["error"]["code"], -32602);
    }
    for (name, args) in [
        ("codedb_index", json!({})),
        ("codedb_bundle", json!({"ops":[]})),
        ("codedb_projects", json!({})),
        ("codedb_search", json!({"query":"fn", "max_results":-1})),
        ("codedb_search", json!({"query":"fn", "path_glob":"../*"})),
        (
            "codedb_read",
            json!({"path":"main.rs","line_start":5,"line_end":2}),
        ),
        ("codedb_read", json!({"path":f.b.join("main.rs")})),
        ("codedb_outline", json!({"path":"..\\b\\main.rs"})),
        ("codedb_list_dir", json!({"path":"../sibling"})),
        (
            "codedb_callpath",
            json!({"from":"a","to":"b","from_path":"src/../main.rs"}),
        ),
        (
            "codedb_context",
            json!({"task":"find functions","semantic":"hybrid"}),
        ),
        (
            "codedb_context",
            json!({"task":"find functions","document_hops":1}),
        ),
        ("codedb_status", json!(["not an object"])),
    ] {
        assert_eq!(client.call(name, args).await["error"]["code"], -32602);
    }
    assert_eq!(
        client
            .request("tools/call", json!({"name":"codedb_read","path":"main.rs"}))
            .await["error"]["code"],
        -32602
    );
    assert_eq!(
        client.request("roots/list", json!({})).await["error"]["code"],
        -32601
    );
    assert!(!f.data.join("tools/codedb").exists(), "discovery is lazy");
    client
        .send(
            json!({"jsonrpc":"2.0","method":"notifications/roots/list_changed",
        "params":{"roots":[{"uri":format!("file://{}", f.b.display())}]}}),
        )
        .await;
    let context = client
        .call("codedb_context", json!({"task":"find mark_alpha"}))
        .await;
    let text = context["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("./main.rs: fn mark_alpha"), "{context}");
    assert!(!text.contains("mark_beta"));
    client.close().await;
}

async fn isolation(a: &mut Client, b: &mut Client, tree: &Path) {
    assert!(a.search("mark_alpha").await.contains("fn mark_alpha"));
    assert!(b.search("mark_beta").await.contains("fn mark_beta"));
    assert!(!a.search("mark_beta").await.contains("fn mark_beta"));
    assert!(!b.search("mark_alpha").await.contains("fn mark_alpha"));
    for path in [
        "ignored.rs",
        "excluded.rs",
        "tracked.rs",
        "outside.rs",
        "sibling/main.rs",
        "alias.rs",
        "codedb_hidden.rs",
        "cache/internal.rs",
    ] {
        failed(
            &a.call("codedb_read", json!({"path":path})).await,
            "path_denied",
        );
    }
    fs::write(tree.join("main.rs"), "fn mark_fresh() {}\n").unwrap();
    assert!(a.search("mark_fresh").await.contains("fn mark_fresh"));
    assert!(!a.search("mark_alpha").await.contains("fn mark_alpha"));
    assert!(b.search("mark_beta").await.contains("fn mark_beta"));
    assert_eq!(
        fs::read_to_string(tree.join("codedb.snapshot")).unwrap(),
        "PRIVATE_SENTINEL"
    );
}

#[tokio::test]
async fn codedb_bridge_isolates_linked_trees_and_refreshes_without_checkout_writes() {
    let f = Case::new();
    let mut a = f.connect(&f.a).await;
    let mut b = f.connect(&f.b).await;
    isolation(&mut a, &mut b, &f.a).await;
    let mut duplicate = f.connect(&f.a).await;
    failed(&duplicate.call("codedb_status", json!({})).await, "busy");
    a.close().await;
    assert!(duplicate.search("mark_fresh").await.contains("mark_fresh"));
    fs::write(f.a.join("added.rs"), "fn newly_added() {}").unwrap();
    assert!(
        duplicate
            .search("newly_added")
            .await
            .contains("newly_added")
    );
    fs::remove_file(f.a.join("added.rs")).unwrap();
    symlink(f.b.join("main.rs"), f.a.join("added.rs")).unwrap();
    assert!(
        !duplicate
            .search("newly_added")
            .await
            .contains("newly_added")
    );
    assert!(!duplicate.search("mark_beta").await.contains("mark_beta"));
    duplicate.close().await;
    b.close().await;
}

async fn start_block(client: &mut Client, query: &str) {
    client
        .send(json!({"jsonrpc":"2.0","id":77,"method":"tools/call",
        "params":{"name":"codedb_search","arguments":{"query":query}}}))
        .await;
}

#[tokio::test]
async fn codedb_bridge_discards_racing_index_and_reaps_blocked_children() {
    let f = Case::new();
    let mut client = f.connect(&f.a).await;
    start_block(&mut client, "pause").await;
    let (home, _) = f.blocked().await;
    fs::write(f.a.join("main.rs"), "fn changed() {}").unwrap();
    fs::write(home.join("release"), "").unwrap();
    let stale = client.read().await;
    failed(&stale, "scope_changed");
    assert!(!stale.to_string().contains("old-index-result"));
    start_block(&mut client, "block").await;
    let (home, pid) = f.blocked().await;
    client
        .send(json!({"jsonrpc":"2.0","method":"notifications/cancelled",
        "params":{"requestId":77}}))
        .await;
    assert_eq!(client.request("ping", json!({})).await["result"], json!({}));
    assert!(!Path::new("/proc").join(pid).exists());
    assert!(!home.exists());
    start_block(&mut client, "block").await;
    let (home, pid) = f.blocked().await;
    client.close().await;
    assert!(!Path::new("/proc").join(pid).exists());
    assert!(!home.exists());
}

#[tokio::test]
async fn codedb_bridge_rejects_unsafe_pin_index_failure_and_changed_binding() {
    let f = Case::new();
    assert!(
        codedb::worker_server(&f.data, &f.a).is_none(),
        "not the real pin"
    );
    fs::write(f.a.join("index_failure.rs"), "fn example() {}").unwrap();
    let mut client = f.connect(&f.a).await;
    failed(
        &client.call("codedb_status", json!({})).await,
        "unavailable",
    );
    fs::remove_file(f.a.join("index_failure.rs")).unwrap();
    assert!(client.search("mark_alpha").await.contains("mark_alpha"));
    fs::rename(f.a.join(".git"), f.a.join("moved")).unwrap();
    fs::copy(f.b.join(".git"), f.a.join(".git")).unwrap();
    let reply = client.call("codedb_status", json!({})).await;
    assert_eq!(reply["result"]["isError"], true);
    client.close().await;
    fs::set_permissions(&f.pin, fs::Permissions::from_mode(0o777)).unwrap();
    let mut unsafe_mode = f.connect(&f.b).await;
    failed(
        &unsafe_mode.call("codedb_status", json!({})).await,
        "unavailable",
    );
    unsafe_mode.close().await;
    fs::remove_file(&f.pin).unwrap();
    assert!(codedb::worker_server(&f.data, &f.b).is_none());
    symlink(f.b.join("main.rs"), &f.pin).unwrap();
    let mut symlinked = f.connect(&f.b).await;
    failed(
        &symlinked.call("codedb_status", json!({})).await,
        "unavailable",
    );
    symlinked.close().await;
}

#[tokio::test]
#[ignore = "requires an explicitly supplied verified 0.2.5866 Linux binary"]
async fn codedb_bridge_real_pin() {
    let f = Case::new();
    fs::copy(
        std::env::var_os("SAKTI_TEST_CODEDB").expect("see development guide"),
        &f.pin,
    )
    .unwrap();
    fs::set_permissions(&f.pin, fs::Permissions::from_mode(0o700)).unwrap();
    let mut a = f.real(&f.a).await;
    let mut b = f.real(&f.b).await;
    isolation(&mut a, &mut b, &f.a).await;
    let local = a
        .call("codedb_context", json!({"task":"find mark_fresh"}))
        .await;
    assert_eq!(local["result"]["isError"], false, "{local}");
    assert!(!local.to_string().contains("PRIVATE_SENTINEL"));
    a.close().await;
    b.close().await;
}
