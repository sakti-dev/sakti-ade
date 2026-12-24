use super::{
    codedb_tools::{CodeDbError, UnindexedFallbackInvoker},
    declarations::*,
    formatter::{ScriptOutput, Status},
    paths::{PathError, ProjectMount},
    roles::CodemodeRole::*,
    *,
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

struct Fixture {
    temp: tempfile::TempDir,
    root: PathBuf,
    policy: PathPolicy,
    registry: CodemodeRegistry,
}

impl Fixture {
    fn new(role: CodemodeRole) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir(&root).unwrap();
        let home = temp.path().join("home");
        let host = temp.path().join("host");
        for dir in [&home, &host] {
            fs::create_dir(dir).unwrap();
        }
        let policy = PathPolicy {
            role,
            host_data_dir: host,
            home_dir: Some(home),
            projects: vec![ProjectMount {
                project_id: "project-id".into(),
                name: "Demo".into(),
                worktree_root: root.clone(),
                pinned_commit: None,
            }],
            other_registered_project_roots: Vec::new(),
            allowed_external_roots: None,
        };
        Self {
            temp,
            root,
            policy,
            registry: CodemodeRegistry::default(),
        }
    }
    async fn call(&self, name: &str, args: Value) -> Result<Value> {
        self.registry
            .execute_core_tool(&self.policy, name, args, &UnindexedFallbackInvoker)
            .await
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "fixture git failed: {args:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().into()
    }
    fn init(&mut self) -> String {
        self.git(&["init", "-q", "-b", "main"]);
        fs::create_dir(self.root.join("src")).unwrap();
        fs::write(self.root.join("src/code.rs"), "pub fn frozen() {}\n").unwrap();
        self.git(&["add", "src"]);
        self.git(&["commit", "-qm", "baseline"]);
        let pin = self.git(&["rev-parse", "HEAD"]);
        self.policy.projects[0].pinned_commit = Some(pin.clone());
        pin
    }
}

#[test]
fn api_catalog_scoped_ranked_named_and_unknown() {
    let r = CodemodeRegistry::default();
    let api = |role, args: &[Value]| r.handle_api_call(role, args).unwrap();
    assert_eq!(CODEMODE_TOOL_NAME, "sakti_codemode");
    assert_eq!(codemode_tool_input_schema()["required"], json!(["code"]));
    assert!(!api(Captain, &[]).contains("edit:"));
    assert!(api(LeaderBuild, &[]).contains("codedb (6)"));
    assert!(!api(LeaderBuild, &[]).contains("git ("));
    assert!(api(LeaderBuild, &[json!("codedb")]).contains("codedb.context("));
    let batch = api(LeaderBuild, &[json!("read"), json!("edit")]);
    assert!(batch.contains("read(args:") && batch.contains("edit(args:"));
    assert!(!batch.contains("tools.read("));
    assert!(api(Captain, &[json!({"query":"SYMBOL","limit":1})]).contains("codedb.symbol("));
    assert!(api(Captain, &[json!("codedb.symbl")]).contains("codedb.symbol"));
    for removed in [
        "codedb_list_dir",
        "codedb_read",
        "codedb_search",
        "codedb_status",
        "codedb.list_dir",
        "codedb.read",
        "codedb.search",
        "codedb.status",
        "git.status",
        "git.diff",
        "git.log",
        "git.show",
        "git.branches",
        "move:",
        "rm:",
    ] {
        assert!(!api(LeaderBuild, &[]).contains(removed), "{removed}");
        assert!(
            !api(LeaderBuild, &[json!("codedb")]).contains(removed),
            "{removed}"
        );
    }
    assert!(!api(Verify, &[]).contains("codedb"));
    assert!(!api(SubagentGeneral, &[]).contains("read:"));
}

#[test]
fn catalog_view_and_named_discovery_match_and_track_visible_changes_only() {
    let mut registry = CodemodeRegistry::default();
    let mut d = catalog::doc(
        "example.inspect",
        Some("example"),
        "View this record.",
        "Use its ID.",
        "{id:'A'}",
        catalog::object("id:s"),
        catalog::object("summary:s"),
    );
    let first = registry.model_catalog_view(BuildWorker, &[d.clone()]);
    assert_eq!(
        first,
        registry.model_catalog_view(BuildWorker, &[d.clone()])
    );
    assert_eq!(
        first["example.inspect"],
        "example.inspect(args: { id: string }): Promise<{ summary: string }> // View this record.\nUse its ID.\nreturn text(await example.inspect({id:'A'}));"
    );
    assert!(!first["read"].contains("project?: string"));
    assert!(registry.model_catalog_view(Captain, &[])["read"].contains("project?: string"));
    assert!(
        !registry
            .model_catalog_view(Verify, &[])
            .contains_key("bash")
    );
    assert!(
        !registry
            .model_catalog_view(Captain, &[])
            .contains_key("example.inspect")
    );
    assert!(registry.model_catalog_view(SubagentGeneral, &[]).is_empty());
    let original =
        |doc: &ToolDoc| registry.model_catalog_view(BuildWorker, std::slice::from_ref(doc));
    d.input_schema = catalog::object("key:s");
    let changed = original(&d);
    let diff: Vec<_> = first
        .keys()
        .filter(|k| first[*k] != changed[*k])
        .map(String::as_str)
        .collect();
    assert_eq!(diff, vec!["example.inspect"]);
    d.guidelines.push("Rule ".repeat(500));
    let long = original(&d);
    assert!(long["example.inspect"].chars().count() < 1000);
    d.guidelines.push("New trailing rule".into());
    assert_ne!(long["example.inspect"], original(&d)["example.inspect"]);
    registry.index_scope = Some(false);
    assert!(
        !registry
            .model_catalog_view(BuildWorker, &[])
            .contains_key("codedb.context")
    );

    // Schema, not example text, is authoritative for the callable arms.
    let doc = registry
        .handle_api_call(LeaderBuild, &[json!("bash")])
        .unwrap();
    let sig = doc.lines().find(|s| s.starts_with("bash(args:")).unwrap();
    let (input, _) = sig.split_once("): Promise<").unwrap();
    for field in [
        "command: string",
        "cwd?: string",
        "pipe?: string",
        "timeout_ms?: number",
        "id: string",
        "id?: never",
        "command?: never",
        " | ",
    ] {
        assert!(input.contains(field), "{input}");
    }
    assert!(!input.contains("project") && !input.contains("tools."));
    let run = r#"return text(await bash({ command: "npm run test", pipe: "grep FAIL" }));"#;
    let replay = r#"return text(await bash({ id: "<Output ID from the earlier receipt>", pipe: "grep -C 3 FAIL" }));"#;
    assert!(doc.contains(&format!("{run}\n{replay}")));
    assert!(doc.contains("Keep pipelines that are part of the operation inside command."));
    assert!(doc.contains("Search again: await bash("));
    let schema = &registry.tools["bash"].input_schema;
    let arms = schema["oneOf"].as_array().unwrap();
    assert_eq!(arms.len(), 2);
    assert!(arms.iter().all(|a| a["additionalProperties"] == false));
}

#[test]
fn outer_descriptor_reflects_active_role_authority_and_domain_groups() {
    let r = CodemodeRegistry::default();
    let captain = port::render_descriptor_description(
        &r,
        Captain,
        true,
        false,
        &[
            "project.list".into(),
            "mission.propose".into(),
            "skill.read".into(),
            "subagent.run".into(),
        ],
    );
    assert!(captain.contains("Tools: find, grep, ls, read, web_fetch."));
    assert!(captain.contains("Groups: codedb, mission, project, skill, subagent."));
    assert!(!captain.contains("bash"));
    assert!(!captain.contains("edit"));
    assert!(!captain.contains("git"));

    let captain_no_projects =
        port::render_descriptor_description(&r, Captain, false, false, &["project.list".into()]);
    assert!(!captain_no_projects.contains("codedb"));

    let worker_with_auth = port::render_descriptor_description(
        &r,
        BuildWorker,
        true,
        true,
        &["worker.complete".into(), "script.manage".into()],
    );
    assert!(worker_with_auth.contains(
        "Tools: apply_patch, bash, edit, find, grep, hashline_edit, ls, read, web_fetch, write."
    ));
    assert!(worker_with_auth.contains("return text(...values)"));
    assert!(worker_with_auth.contains("Sakti saves the command's output before filtering"));
    assert!(worker_with_auth.contains("Groups: codedb, script, worker."));
    assert!(!worker_with_auth.contains("git"));

    let worker_no_auth = port::render_descriptor_description(
        &r,
        BuildWorker,
        true,
        false,
        &["worker.complete".into()],
    );
    assert!(!worker_no_auth.contains("bash"));
    assert!(!worker_no_auth.contains("before filtering"));

    let specify = port::render_descriptor_description(
        &r,
        LeaderSpecify,
        true,
        true,
        &["specify.propose_plan".into()],
    );
    assert!(specify.contains(
        "Tools: apply_patch, bash, edit, find, grep, hashline_edit, ls, read, web_fetch, write."
    ));
    assert!(specify.contains("Groups: codedb, specify."));

    let onboarding = port::render_descriptor_description(
        &r,
        ProjectOnboarding,
        true,
        true,
        &["onboarding.propose_setup".into()],
    );
    assert!(onboarding.contains(
        "Tools: apply_patch, bash, edit, find, grep, hashline_edit, ls, read, web_fetch, write."
    ));
    assert!(onboarding.contains("Groups: codedb, onboarding."));

    let verify = port::render_descriptor_description(
        &r,
        Verify,
        true,
        false,
        &[
            "verify.commit".into(),
            "verify.diff".into(),
            "verify.submit_verdict".into(),
        ],
    );
    assert!(verify.contains("Tools: find, grep, ls, read."));
    assert!(verify.contains("Groups: codedb, verify."));
    assert!(!verify.contains("bash"));
    assert!(!verify.contains("edit"));
    assert!(!verify.contains("web_fetch"));
    assert!(!verify.contains("git"));
    assert!(!approvals::needs_approval(
        crate::lifecycle_contract::PermissionMode::AskForApproval,
        "web_fetch"
    ));

    let verify_unindexed = port::render_descriptor_description(
        &r,
        Verify,
        false,
        false,
        &["verify.submit_verdict".into()],
    );
    assert!(!verify_unindexed.contains("codedb"));

    let assessment = port::render_descriptor_description(
        &r,
        Assessment,
        false,
        false,
        &["assessment.submit_merge_candidate".into()],
    );
    assert!(!assessment.contains("\nTools:"));
    assert!(assessment.contains("Groups: assessment."));

    let general = port::render_descriptor_description(&r, SubagentGeneral, true, false, &[]);
    assert!(!general.contains("\nTools:"));
    assert!(!general.contains("\nGroups:"));
}

fn mcp_tool(i: usize, example: usize, signature: usize) -> ToolDoc {
    let mut doc = catalog::doc(
        &format!("mcp_demo.item_{i}"),
        Some("mcp_demo"),
        "Inspect a record.",
        "One request.",
        "{}",
        json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}),
        json!({"$defs":{"item":{"type":"object","title":"Item","properties":{"ok":{"type":"boolean"}}}},
            "type":"array","items":{"$ref":"#/$defs/item"}}),
    );
    doc.is_mcp = true;
    doc.examples = vec!["e".repeat(example)];
    doc.mcp_annotations = Some(json!({"readOnlyHint":true}));
    for n in 0..signature {
        doc.input_schema["properties"][format!("optional_{n}")] = json!({"type":"number"});
    }
    doc
}

#[test]
fn discovery_mcp_hoists_budget_tiers_and_degenerate_schema() {
    let render = |n, ex, sig| {
        let mut r = CodemodeRegistry::default();
        r.register_mcp(
            NamespaceDoc {
                name: "mcp_demo".into(),
                summary: "Demo".into(),
                guide: Some("Browse.".into()),
                is_mcp: true,
            },
            (0..n).map(|i| mcp_tool(i, ex, sig)).collect(),
        )
        .unwrap();
        assert!(!r.handle_api_call(Verify, &[]).unwrap().contains("mcp_demo"));
        r.handle_api_call(Captain, &[json!("mcp_demo")]).unwrap()
    };
    let full = render(2, 10, 1);
    for needle in [
        "CallToolResult<Array<Item>>",
        "readOnlyHint",
        "eeeeeeeeee",
        "res.structuredContent",
        "Browse.",
    ] {
        assert!(full.contains(needle));
    }
    assert_eq!(full.matches("type McpContent =").count(), 1);
    assert_eq!(full.matches("type Item =").count(), 1);
    let compact = render(4, 3000, 0);
    assert!(compact.contains("mcp_demo.item_0(args:") && !compact.contains("eeeeeeeeee"));
    let idx = render(12, 3000, 45);
    assert!(
        idx.contains("Call api(\"tool_name\")")
            && !idx.contains("(args:")
            && idx.chars().count() <= 6000
    );
    let mut writer = TypeWriter::default();
    assert_eq!(
        writer.schema(&json!({"type":"string","description":"x".repeat(17_000)})),
        "unknown"
    );
    assert!(writer.schema(&json!({"allOf":[{"$ref":"#/definitions/A"},{"type":"null"}],"definitions":{"A":{"enum":["x","y"]}}})).contains("A & null"));
}

#[test]
fn playbook_and_single_project_type_projection() {
    let r = CodemodeRegistry::default();
    for role in [
        ProjectOnboarding,
        BuildWorker,
        Captain,
        LeaderSpecify,
        Verify,
    ] {
        let d = r.handle_api_call(role, &[json!("read")]).unwrap();
        assert_eq!(
            d.contains("project?: string"),
            !capabilities(role).single_project
        );
    }
    let mut multi = r.clone();
    multi.multiple_projects = true;
    let read = multi
        .handle_api_call(BuildWorker, &[json!("read")])
        .unwrap();
    assert!(read.contains("project?: string"));
    assert!(multi.model_catalog_view(BuildWorker, &[])["read"].contains("project?: string"));
    let p = r.render_granted_prompt_instructions(LeaderBuild, "transport_execute", &[], Some("p1"));
    for text in [
        "transport_execute",
        "edit(args:",
        "await codedb.context({project:",
        "codedb",
        "orchestration",
    ] {
        assert!(p.contains(text), "missing {text} in {p}");
    }
    assert!(
        !r.render_prompt_instructions(Verify, "")
            .contains("edit(args:")
    );
    for role in [Verify, SubagentExplore, SubagentGeneral] {
        assert!(!capabilities(role).allow_additive_native_tools);
    }
    let single = r.render_prompt_instructions(ProjectOnboarding, "");
    assert!(single.contains("await codedb.context({task:"));
    for prompt in [&p, &single] {
        assert!(prompt.contains("Ask one concrete question per lookup"));
        assert!(prompt.contains("Use codedb.explain for a known symbol"));
        assert!(prompt.contains("If the matches are unrelated, narrow the question"));
    }
    let unscoped = CodemodeRegistry {
        index_scope: Some(false),
        ..r
    };
    for role in [Captain, Verify, SubagentGeneral, Assessment] {
        let prompt = unscoped.render_prompt_instructions(role, "");
        assert!(!prompt.contains("Code discovery with CodeDB"), "{prompt}");
        assert!(!prompt.contains("codedb.context"), "{prompt}");
        assert!(!prompt.contains("await ls("), "{prompt}");
        assert!(prompt.contains("text(await api());"));
    }
}

#[tokio::test]
async fn read_pages_large_lines_binary_and_pinned_view() {
    let mut f = Fixture::new(BuildWorker);
    f.init();
    fs::write(f.root.join("src/code.rs"), "dirty\n").unwrap();
    fs::write(
        f.root.join("page"),
        format!("one\r\n{}\r\nthree", "é".repeat(24_000)),
    )
    .unwrap();
    let page = f
        .call("read", json!({"path":"page","offset":2,"limit":1}))
        .await
        .unwrap();
    assert_eq!(page["content"].as_str().unwrap().len(), 48_000);
    assert_eq!(page["end_line"], 2);
    assert_eq!(page["total_lines"], 3);
    assert_eq!(page["truncated"], true);
    fs::write(f.root.join("big"), "🐈".repeat(20_000)).unwrap();
    assert_eq!(
        f.call("read", json!({"path":"big"})).await.unwrap()["content"]
            .as_str()
            .unwrap()
            .len(),
        65_536
    );
    fs::write(f.root.join("bin.png"), [0xff, 0]).unwrap();
    let b = f.call("read", json!({"path":"bin.png"})).await.unwrap();
    assert_eq!(b["binary"], true);
    assert_eq!(b["mime_hint"], "image/png");
    f.policy.role = Verify;
    assert_eq!(
        f.call("read", json!({"path":"src/code.rs"})).await.unwrap()["content"],
        "pub fn frozen() {}"
    );
    assert!(f.call("read", json!({"path":"page"})).await.is_err());
    assert_eq!(
        f.call("ls", json!({"path":"src"})).await.unwrap()["entries"][0]["name"],
        "code.rs"
    );
    assert_eq!(
        f.call("find", json!({"pattern":"*.rs"})).await.unwrap()["files"],
        json!(["src/code.rs"])
    );
    assert_eq!(
        f.call("grep", json!({"pattern":"frozen"})).await.unwrap()["total_shown"],
        1
    );
}

#[tokio::test]
async fn deterministic_directory_and_ignore_aware_search() {
    let f = Fixture::new(BuildWorker);
    fs::create_dir(f.root.join("src")).unwrap();
    fs::create_dir(f.root.join(".git")).unwrap();
    fs::write(f.root.join(".gitignore"), "*.skip\n").unwrap();
    for name in ["src/good.rs", "ignore.skip", ".git/private"] {
        fs::write(f.root.join(name), "before\nA.b\naXb\nend").unwrap();
    }
    let ls = f.call("ls", json!({"limit":1})).await.unwrap();
    assert_eq!(ls["truncated"], true);
    assert_eq!(
        f.call("find", json!({"pattern":"src/**/*.rs"}))
            .await
            .unwrap()["files"],
        json!(["src/good.rs"])
    );
    let g = f
        .call(
            "grep",
            json!({"pattern":"a.b","literal":true,"ignoreCase":true,"context":1}),
        )
        .await
        .unwrap();
    assert_eq!(g["total_shown"], 1);
    assert_eq!(g["matches"][0]["before"], json!(["before"]));
    assert_eq!(g["matches"][0]["after"], json!(["aXb"]));
    assert_eq!(g["matches"][0]["line"], 2);
    let g = f
        .call(
            "grep",
            json!({"pattern":"a.b","ignore_case":true,"glob":"*.rs","limit":1}),
        )
        .await
        .unwrap();
    assert_eq!(g["truncated"], true);
}

#[tokio::test]
async fn exact_edits_original_spans_aliases_atomic_bom_and_crlf() {
    let f = Fixture::new(BuildWorker);
    fs::write(f.root.join("a"), "\u{feff}one\r\ntwo\r\nthree\r\n").unwrap();
    let result=f.call("edit",json!({"path":"a","edits":r#"[{"oldText":"two","newText":"2"},{"old_text":"three","new_text":"3"}]"#})).await.unwrap();
    assert_eq!(result["first_changed_line"], 2);
    assert!(result["diff"].as_str().unwrap().contains("+2"));
    assert_eq!(
        fs::read_to_string(f.root.join("a")).unwrap(),
        "\u{feff}one\r\n2\r\n3\r\n"
    );
    f.call("edit", json!({"path":"a","oldText":"one","newText":"111"}))
        .await
        .unwrap();
    for (a, msg) in [
        (
            json!({"path":"a","oldText":"absent","newText":"x"}),
            "not found",
        ),
        (
            json!({"path":"a","old_text":"11","new_text":"x"}),
            "matched 2 times",
        ),
        (
            json!({"path":"a","edits":[{"old_text":"111","new_text":"A"},{"old_text":"111\n2","new_text":"B"}]}),
            "overlap",
        ),
    ] {
        assert!(
            f.call("edit", a)
                .await
                .unwrap_err()
                .0
                .to_string()
                .contains(msg)
        );
    }
    let (a, b) = tokio::join!(
        f.call("edit", json!({"path":"a","oldText":"111","newText":"A"})),
        f.call("edit", json!({"path":"a","oldText":"3","newText":"C"}))
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(
        fs::read_to_string(f.root.join("a")).unwrap(),
        "\u{feff}A\r\n2\r\nC\r\n"
    );
}

#[tokio::test]
async fn anchored_read_defaults_and_hashline_edit_round_trip() {
    let mut f = Fixture::new(BuildWorker);
    f.init();
    fs::write(
        f.root.join("src/code.rs"),
        "pub fn one() {}\npub fn two() {}\n",
    )
    .unwrap();
    fs::write(f.root.join("bin.png"), [0xff, 0]).unwrap();
    let ext = f.temp.path().join("outside.txt");
    fs::write(&ext, "external\n").unwrap();

    // Write-capable role on mutable worktree file gets tag + anchored_content by default.
    let anchored = f.call("read", json!({"path":"src/code.rs"})).await.unwrap();
    let tag = anchored["tag"].as_str().expect("tag present").to_owned();
    assert_eq!(tag.len(), 4);
    assert!(
        anchored["anchored_content"]
            .as_str()
            .unwrap()
            .starts_with(&format!("[src/code.rs#{tag}]\n1:pub fn one() {{}}"))
    );

    // format:"raw" omits anchors.
    let raw = f
        .call("read", json!({"path":"src/code.rs","format":"raw"}))
        .await
        .unwrap();
    assert!(raw.get("tag").is_none());
    assert!(raw.get("anchored_content").is_none());

    // Binary and external reads omit anchors.
    let bin = f.call("read", json!({"path":"bin.png"})).await.unwrap();
    assert!(bin.get("tag").is_none());
    let ext_read = f.call("read", json!({"path":ext})).await.unwrap();
    assert!(ext_read.get("tag").is_none());

    // Edit with hashline_edit, then chain a second edit using returned tag.
    let edit1 = f
        .call(
            "hashline_edit",
            json!({"input": format!("[src/code.rs#{tag}]\nPUT 2.=2:\n+pub fn two_v2() {{}}")}),
        )
        .await
        .unwrap();
    let tag2 = edit1["tag"].as_str().unwrap().to_owned();
    assert_ne!(tag, tag2);
    assert_eq!(edit1["first_changed_line"], 2);
    assert_eq!(edit1["edits_applied"], 1);

    let edit2 = f
        .call(
            "hashline_edit",
            json!({"input": format!("[src/code.rs#{tag2}]\nPUT <1:\n+// banner")}),
        )
        .await
        .unwrap();
    assert_eq!(edit2["first_changed_line"], 1);
    assert_eq!(
        fs::read_to_string(f.root.join("src/code.rs")).unwrap(),
        "// banner\npub fn one() {}\npub fn two_v2() {}\n"
    );

    // External modification causes stale-tag rejection carrying the fresh tag.
    fs::write(f.root.join("src/code.rs"), "completely changed\n").unwrap();
    let stale_err = f
        .call(
            "hashline_edit",
            json!({"input": format!("[src/code.rs#{tag2}]\nPUT 1.=1:\n+nope")}),
        )
        .await
        .unwrap_err();
    assert!(
        stale_err
            .0
            .to_string()
            .contains("file changed between read and edit")
    );

    // Read-only roles (Captain and Verify) do not get anchored_content and cannot call hashline_edit.
    f.policy.role = Captain;
    let cap_read = f.call("read", json!({"path":"src/code.rs"})).await.unwrap();
    assert!(cap_read.get("tag").is_none());
    assert!(
        f.call(
            "hashline_edit",
            json!({"input":"[src/code.rs#0000]\nPUT 1.=1:\n+x"})
        )
        .await
        .is_err()
    );
    f.policy.role = Verify;
    let ver_read = f.call("read", json!({"path":"src/code.rs"})).await.unwrap();
    assert!(ver_read.get("tag").is_none());
}

#[tokio::test]
async fn apply_patch_confines_paths_blocks_symlinks_and_handles_multi_file_ops() {
    let f = Fixture::new(BuildWorker);
    let ext = f.temp.path().join("external");
    fs::create_dir(&ext).unwrap();
    fs::write(ext.join("victim.txt"), "safe\n").unwrap();
    symlink(ext.join("victim.txt"), f.root.join("escape.txt")).unwrap();
    symlink(&ext, f.root.join("linked")).unwrap();

    // Multi-file patch: add, update+move, add+delete.
    let patch = r#"*** Begin Patch
*** Add File: a/one.txt
+hello
+world
*** Update File: a/one.txt
*** Move to: b/two.txt
@@
 hello
-world
+sakti
*** Add File: temp.txt
+remove me
*** Delete File: temp.txt
*** End Patch"#;
    let res = f
        .call("apply_patch", json!({"input": patch}))
        .await
        .unwrap();
    assert_eq!(res["added"], json!(["a/one.txt", "temp.txt"]));
    assert_eq!(res["modified"], json!(["b/two.txt"]));
    assert_eq!(res["deleted"], json!(["temp.txt"]));
    assert_eq!(
        fs::read_to_string(f.root.join("b/two.txt")).unwrap(),
        "hello\nsakti\n"
    );
    assert!(!f.root.join("a/one.txt").exists());
    assert!(!f.root.join("temp.txt").exists());

    // Any bad path in a multi-file patch rejects before mutating earlier hunks.
    for bad in [
        "../outside.txt",
        ".git/config",
        "escape.txt",
        "linked/victim.txt",
    ] {
        let evil = format!(
            "*** Begin Patch\n*** Add File: untouched.txt\n+nope\n*** Add File: {bad}\n+pwn\n*** End Patch"
        );
        assert!(
            f.call("apply_patch", json!({"input": evil})).await.is_err(),
            "{bad}"
        );
        assert!(!f.root.join("untouched.txt").exists(), "{bad}");
        assert_eq!(
            fs::read_to_string(ext.join("victim.txt")).unwrap(),
            "safe\n"
        );
    }

    // Tiered editing guidance appears on all three editing tools.
    for tool in ["hashline_edit", "apply_patch", "edit"] {
        let doc = f
            .registry
            .handle_api_call(BuildWorker, &[json!(tool)])
            .unwrap();
        assert!(
            doc.contains("Try hashline_edit first when read returns anchors."),
            "missing tiered edit guidance in {tool}"
        );
    }
}

#[tokio::test]
async fn write_confined_and_removed_tools_rejected() {
    let f = Fixture::new(BuildWorker);
    let ext = f.temp.path().join("external");
    fs::create_dir(&ext).unwrap();
    symlink(&ext, f.root.join("outside")).unwrap();
    for path in [
        "/tmp/no",
        "../no",
        ".git/config",
        "a/.git/file",
        "outside/no",
        ".",
    ] {
        assert!(
            f.call("write", json!({"path":path,"content":"x"}))
                .await
                .is_err(),
            "{path}"
        );
    }
    let write = f
        .call("write", json!({"path":"nested/a","content":"hello"}))
        .await
        .unwrap();
    assert_eq!(write["bytes_written"], 5);
    assert_eq!(write["created"], true);
    assert!(
        f.call("move", json!({"from":"nested/a","to":"nested/b"}))
            .await
            .is_err()
    );
    assert!(
        f.call("rm", json!({"path":"nested","recursive":true}))
            .await
            .is_err()
    );
    assert!(f.root.join("nested/a").is_file() && ext.read_dir().unwrap().next().is_none());
}

#[test]
fn project_selection_structured_choices_and_pin_required() {
    let mut f = Fixture::new(Captain);
    assert_eq!(f.policy.project(None).unwrap().project_id, "project-id");
    let mut other = f.policy.projects[0].clone();
    other.project_id = "two".into();
    f.policy.projects.push(other);
    assert_eq!(f.policy.project(Some("two")).unwrap().project_id, "two");
    assert!(
        matches!(f.policy.project(None),Err(PathError::ProjectRequired{candidates}) if candidates.len()==2)
    );
    assert!(
        matches!(f.policy.project(Some("Demo")),Err(PathError::AmbiguousProject{candidates}) if candidates.len()==2)
    );
    let err = f.policy.resolve_read("file", None).unwrap_err();
    assert_eq!(
        serde_json::to_value(err).unwrap()["candidates"][0],
        json!({"project_id":"project-id","name":"Demo"})
    );
    f.policy.role = Verify;
    assert!(f.policy.resolve_read("file", Some("two")).is_err());
}

#[tokio::test]
async fn external_authority_denylist_and_recursive_scope() {
    let mut f = Fixture::new(Captain);
    let ext = f.temp.path().join("outside");
    fs::create_dir(&ext).unwrap();
    let public = ext.join("public");
    fs::write(&public, "allowed").unwrap();
    for role in [
        Captain,
        LeaderSpecify,
        BuildWorker,
        Verify,
        SubagentGeneral,
        SubagentExplore,
    ] {
        f.policy.role = role;
        assert_eq!(
            f.call("read", json!({"path":public})).await.is_ok(),
            matches!(role, Captain | LeaderSpecify | BuildWorker)
        );
    }
    f.policy.allowed_external_roots = Some(vec![ext.clone()]);
    assert!(f.call("read", json!({"path":public})).await.is_ok());
    f.policy.allowed_external_roots = None;
    f.policy.role = Captain;
    for path in [
        "/proc/self/status",
        "/sys/kernel",
        "/etc/shadow",
        "/etc/gshadow",
    ] {
        assert!(f.policy.resolve_read(path, None).is_err());
    }
    let home = f.policy.home_dir.clone().unwrap();
    for n in [".ssh", ".aws", ".gnupg", ".config/gh", ".kube"] {
        fs::create_dir_all(home.join(n)).unwrap();
        fs::write(home.join(n).join("private"), "secret").unwrap();
        assert!(
            f.call("read", json!({"path":home.join(n).join("private")}))
                .await
                .is_err()
        );
    }
    fs::write(f.policy.host_data_dir.join("private"), "secret").unwrap();
    symlink(&f.policy.host_data_dir, ext.join("alias")).unwrap();
    assert!(
        f.call("read", json!({"path":ext.join("alias/private")}))
            .await
            .is_err()
    );
    let found = f
        .call("grep", json!({"path":f.temp.path(),"pattern":"secret"}))
        .await
        .unwrap();
    assert_eq!(found["total_shown"], 0);
}

#[tokio::test]
async fn removed_git_move_and_rm_are_rejected_across_every_role() {
    let mut f = Fixture::new(BuildWorker);
    let _ = f.init();
    for role in [
        Captain,
        ProjectOnboarding,
        LeaderSpecify,
        LeaderBuild,
        BuildWorker,
        Verify,
        Assessment,
        SubagentExplore,
        SubagentGeneral,
    ] {
        f.policy.role = role;
        for tool in [
            "git.status",
            "git.diff",
            "git.log",
            "git.show",
            "git.branches",
            "move",
            "rm",
        ] {
            assert!(
                f.call(tool, json!({})).await.is_err(),
                "expected {tool} to be rejected for {role:?}"
            );
        }
    }
}

struct Indexed(PathBuf);
impl CodeDbInvoker for Indexed {
    async fn invoke(
        &self,
        root: &Path,
        name: &str,
        args: Value,
    ) -> std::result::Result<Value, CodeDbError> {
        assert_eq!(root, self.0);
        assert_eq!(name, "codedb_context");
        assert_eq!(args["semantic"], "local");
        assert!(args.get("project").is_none());
        Ok(json!({"indexed":true,"matches":[]}))
    }
}
#[tokio::test]
async fn codedb_uses_chosen_worktree_local_only_and_safe_fallback() {
    let mut f = Fixture::new(BuildWorker);
    let fallback = f
        .call("codedb.context", json!({"task":"trace dispatch"}))
        .await
        .unwrap();
    assert_eq!(fallback, codedb_tools::unindexed_response());
    for removed in [
        "codedb_list_dir",
        "codedb_read",
        "codedb_search",
        "codedb_status",
        "codedb.list_dir",
        "codedb.read",
        "codedb.search",
        "codedb.status",
    ] {
        assert!(f.call(removed, json!({})).await.is_err(), "{removed}");
    }
    let out = f
        .registry
        .execute_core_tool(
            &f.policy,
            "codedb.context",
            json!({"task":"trace dispatch","project":"Demo"}),
            &Indexed(f.root.clone()),
        )
        .await
        .unwrap();
    assert_eq!(out["indexed"], true);
    assert!(
        f.call(
            "codedb.context",
            json!({"task":"trace","semantic":"remote"})
        )
        .await
        .is_err()
    );
    f.policy.role = Verify;
    assert!(
        f.call("codedb.context", json!({"task":"trace dispatch"}))
            .await
            .is_err()
    );
}

#[test]
fn formatted_success_failure_partial_and_overflow_are_unicode_safe() {
    let format = |status, items: &[String], console: &[String], error, budget| {
        formatter::format(
            ScriptOutput {
                status,
                elapsed: Duration::from_millis(1250),
                items,
                console,
                error,
            },
            budget,
            Some("A17"),
        )
    };
    let small = format(
        Status::Completed,
        &["a".into(), "b".into()],
        &[],
        None,
        None,
    );
    assert!(!small.truncated && small.text.contains("a\n\nb"));
    let failed = format(
        Status::Failed,
        &["partial".into()],
        &["info".into()],
        Some(("bad", Some(7))),
        None,
    );
    assert!(failed.text.contains(
        "partial\n\n<console_output>\ninfo\n</console_output>\n\nScript error (line 7): bad"
    ));
    let big = format(
        Status::TimedOut,
        &["🐈".repeat(50_000), "TAIL".into()],
        &[],
        None,
        None,
    );
    assert!(
        big.truncated
            && big.text.starts_with("Script timed out")
            && big.text.ends_with("TAIL")
            && big.text.contains("artifact_id=A17")
    );
    assert_eq!(big.text.chars().count(), 40_000);
    assert!(big.overflow_full_text.unwrap().chars().count() > 50_000);
}
