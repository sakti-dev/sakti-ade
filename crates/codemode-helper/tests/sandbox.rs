//! Real child / real wire. Nothing here depends on a provider or a checkout.
use sakti_codemode_helper::ipc::*;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_sakti-codemode-helper");

struct ChildVm {
    child: Child,
    stdin: Option<ChildStdin>,
    output: Receiver<HelperToHost>,
}

impl ChildVm {
    fn spawn() -> Self {
        let mut child = Command::new(BIN)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start helper");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, output) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = line.unwrap();
                assert!(line.len() <= MAX_IPC_FRAME_BYTES);
                if tx
                    .send(serde_json::from_str(&line).expect("pure NDJSON stdout"))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            child,
            stdin,
            output,
        }
    }

    fn start(code: &str, limits: RuntimeLimits) -> Self {
        let mut vm = Self::spawn();
        vm.send(HostToHelper::Eval {
            code: code.into(),
            catalog_meta: CatalogMeta {
                tools: ["read", "grep", "slow", "codedb.explain", "codedb.symbol"]
                    .map(String::from)
                    .to_vec(),
                namespaces: vec!["codedb".into()],
            },
            store_snapshot: BTreeMap::from([("seed".into(), json!(1))]),
            limits,
        });
        vm
    }

    fn send(&mut self, frame: HostToHelper) {
        let input = self.stdin.as_mut().unwrap();
        serde_json::to_writer(&mut *input, &frame).unwrap();
        input.write_all(b"\n").unwrap();
        input.flush().unwrap();
    }

    fn next(&self) -> HelperToHost {
        self.output
            .recv_timeout(Duration::from_secs(5))
            .expect("helper failed or hung")
    }

    fn call(&self, want: &str) -> (u64, Value) {
        match self.next() {
            HelperToHost::ToolCall {
                call_id,
                name,
                args,
            } => {
                assert_eq!(name, want);
                (call_id, args)
            }
            other => panic!("expected {want}: {other:?}"),
        }
    }

    fn ok(&mut self, id: u64, value: Value) {
        self.send(HostToHelper::ToolResult {
            call_id: id,
            outcome: ToolOutcome::Ok { value },
        });
    }

    fn finish(mut self, status: FinishStatus) -> ExecutionResult {
        let HelperToHost::Finished(result) = self.next() else {
            panic!("unexpected callback");
        };
        assert_eq!(result.status, status, "{result:?}");
        if status != FinishStatus::Completed {
            assert!(result.store_writes.is_none());
        }
        // Keep stdin OPEN: the helper must terminate without a second handshake.
        let start = Instant::now();
        loop {
            if let Some(code) = self.child.try_wait().unwrap() {
                assert!(code.success());
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "helper didn't exit"
            );
            thread::sleep(Duration::from_millis(2));
        }
        assert!(self.output.recv_timeout(Duration::from_secs(1)).is_err());
        result
    }
}

impl Drop for ChildVm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn run(code: &str, status: FinishStatus) -> ExecutionResult {
    ChildVm::start(code, RuntimeLimits::default()).finish(status)
}

#[test]
fn concurrent_calls_correlate_out_of_order_replies_and_preserve_emissions() {
    let mut vm = ChildVm::start(
        r#"
text("before");
const pair = await Promise.all([read({path:"a"}), grep({q:"z"}), codedb.explain({name:"f"})]);
console.log("pair", pair); return pair;
"#,
        RuntimeLimits::default(),
    );
    let (a, args) = vm.call("read");
    assert_eq!(args, json!({"path":"a"}));
    let (b, args) = vm.call("grep");
    assert_eq!(args, json!({"q":"z"}));
    let (c, args) = vm.call("codedb.explain");
    assert_eq!(args, json!({"name":"f"}));
    assert!(b > a && c > b);
    vm.ok(c, json!(3));
    vm.ok(b, json!(2));
    vm.ok(a, json!(1));
    let r = vm.finish(FinishStatus::Completed);
    assert_eq!(r.items, ["before", "[1,2,3]"]);
    assert_eq!(
        r.console,
        [ConsoleEntry {
            level: "log".into(),
            text: "pair [1,2,3]".into()
        }]
    );
}

#[test]
fn api_is_the_only_discovery_global() {
    let mut vm = ChildVm::start(
        r#"
text([typeof ALL_TOOLS, typeof searchTools, typeof describeTool]);
return await Promise.all([api(), api("git"), api({query:"diff"}), api("read","grep")]);
"#,
        RuntimeLimits::default(),
    );
    for expected in [
        json!([]),
        json!(["git"]),
        json!([{"query":"diff"}]),
        json!(["read", "grep"]),
    ] {
        let HelperToHost::DiscoveryCall { call_id, args } = vm.next() else {
            panic!("not discovery");
        };
        assert_eq!(json!(args), expected);
        vm.send(HostToHelper::DiscoveryResult {
            call_id,
            outcome: DiscoveryOutcome::Ok {
                text: "answer".into(),
            },
        });
    }
    assert_eq!(
        vm.finish(FinishStatus::Completed).items,
        [
            r#"["undefined","undefined","undefined"]"#,
            r#"["answer","answer","answer","answer"]"#,
        ]
    );
}

#[test]
fn unknown_tools_hint_and_structured_rejections_are_catchable() {
    let mut vm = ChildVm::start(
        r#"
try { codedb.explian(); } catch (e) { text(e.message); }
try { await read(null); } catch (e) { return [e.code,e.message,e.details]; }
"#,
        RuntimeLimits::default(),
    );
    let (id, args) = vm.call("read");
    assert_eq!(args, json!({}));
    vm.send(HostToHelper::ToolResult {
        call_id: id,
        outcome: ToolOutcome::Err {
            code: "denied".into(),
            message: "not allowed".into(),
            details: Some(json!({"k":1})),
        },
    });
    let r = vm.finish(FinishStatus::Completed);
    assert!(r.items[0].contains("Did you mean: codedb.explain"));
    assert_eq!(r.items[1], r#"["denied","not allowed",{"k":1}]"#);
}

#[test]
fn calls_and_discovery_share_both_limits() {
    let mut vm = ChildVm::start(
        r#"
const slow = read(); try { await api(); } catch (e) { text(e.message); }
await slow; await read();
try { await api(); } catch (e) { return e.message; }
"#,
        RuntimeLimits {
            max_concurrent_calls: 1,
            max_total_calls: 2,
            ..Default::default()
        },
    );
    for _ in 0..2 {
        let (id, _) = vm.call("read");
        vm.ok(id, Value::Null);
    }
    let r = vm.finish(FinishStatus::Completed);
    assert!(r.items[0].contains("Concurrent tool call limit exceeded (max 1"));
    assert!(r.items[1].contains("Tool call limit exceeded (max 2"));
}

#[test]
fn store_is_cloned_bounded_and_only_committed_on_success_or_exit() {
    for end in [
        "return load('x')",
        "try { exit(load('x')); } catch (_) { store('y',5); }",
    ] {
        let script = format!(
            "store('x', [load('seed')]); load('x').push(9); store('seed',undefined); {end}"
        );
        let r = run(&script, FinishStatus::Completed);
        assert_eq!(r.items, ["[1]"]);
        assert_eq!(
            r.store_writes.unwrap(),
            StoreDelta {
                set: BTreeMap::from([("x".into(), json!([1]))]),
                delete: vec!["seed".into()],
            }
        );
    }
    run(
        "store('hidden',true); throw new Error('no')",
        FinishStatus::Failed,
    );
    let r = ChildVm::start(
        r#"
for (const [k,v] of [["k","éé"],["long-key",1]]) {
    try { store(k,v); } catch(e) { text(e instanceof RangeError); }
}
return [load("k"),load("long-key"),load("seed")];
"#,
        RuntimeLimits {
            max_store_value_bytes: 5,
            max_store_total_bytes: 8,
            ..Default::default()
        },
    )
    .finish(FinishStatus::Completed);
    assert_eq!(r.items, ["true", "true", "[null,null,1]"]);
    assert!(r.store_writes.is_none());
}

#[test]
fn stalled_root_is_reported_without_waiting_for_watchdog() {
    let r = run(
        "text('partial'); store('x',1); await new Promise(() => {})",
        FinishStatus::Stalled,
    );
    assert!(r.duration_ms < 500, "stall took {}ms", r.duration_ms);
    assert_eq!(r.items, ["partial"]);
    assert_eq!(r.error.unwrap().code, "stalled");
}

#[test]
fn both_busy_bytecode_and_self_replenishing_microtasks_time_out() {
    for code in [
        "while(true) {}",
        "function loop() { Promise.resolve().then(loop); } loop(); await new Promise(()=>{});",
    ] {
        let vm = ChildVm::start(
            &format!("text('start'); {code}"),
            RuntimeLimits {
                timeout_ms: 150,
                ..Default::default()
            },
        );
        let r = vm.finish(FinishStatus::TimedOut);
        assert_eq!(r.items, ["start"]);
        assert_eq!(r.error.unwrap().code, "timeout");
        assert!(r.duration_ms < 1500);
    }
}

#[test]
fn host_approval_pauses_then_resumes_the_remaining_deadline() {
    let mut vm = ChildVm::start(
        "return await read()",
        RuntimeLimits {
            timeout_ms: 200,
            ..Default::default()
        },
    );
    let (id, _) = vm.call("read");
    vm.send(HostToHelper::PauseDeadline);
    thread::sleep(Duration::from_millis(350));
    vm.send(HostToHelper::ResumeDeadline);
    vm.ok(id, json!("approved"));
    assert_eq!(vm.finish(FinishStatus::Completed).items, ["approved"]);
}

#[test]
fn abort_or_eof_interrupts_a_wait_or_busy_vm() {
    for (code, eof) in [
        ("await read()", false),
        ("read(); while (true) {}", false),
        ("await read()", true),
    ] {
        let mut vm = ChildVm::start(&format!("store('x',1); {code}"), RuntimeLimits::default());
        vm.call("read");
        if eof {
            drop(vm.stdin.take());
        } else {
            vm.send(HostToHelper::Abort {
                reason: "cancel".into(),
            });
        }
        assert_eq!(
            vm.finish(FinishStatus::Aborted).error.unwrap().code,
            "aborted"
        );
    }
}

#[test]
fn heap_and_stack_exhaustion_are_script_failures() {
    for script in [
        "const arr=[]; for(;;) arr.push(new Array(65536).fill(1));",
        "function deep(n) { return 1 + deep(n+1); } deep(0);",
    ] {
        let r = ChildVm::start(
            script,
            RuntimeLimits {
                memory_limit_bytes: 8 * 1024 * 1024,
                stack_limit_bytes: 512 * 1024,
                ..Default::default()
            },
        )
        .finish(FinishStatus::Failed);
        assert!(r.error.is_some());
    }
}

#[test]
fn user_coordinates_and_partial_results_survive_failure() {
    for blank in ["", "\n"] {
        let source =
            format!("text('step 1');\nconsole.log('dbg');\n{blank}throw new Error('boom')");
        let r = run(&source, FinishStatus::Failed);
        assert_eq!(r.items, ["step 1"]);
        assert_eq!(r.console[0].text, "dbg");
        let e = r.error.unwrap();
        assert_eq!(e.message, "boom");
        assert_eq!(e.line, Some(if blank.is_empty() { 3 } else { 4 }));
    }
    let e = run("text(1);\nconst x = ;", FinishStatus::Failed)
        .error
        .unwrap();
    assert_eq!(e.code, "syntax_error");
    assert_eq!(e.line, Some(2));
}

#[test]
fn sandbox_has_no_ambient_authority_and_tools_are_not_thenable() {
    let r = run(
        r#"
const absent = ["fetch","require","process","setTimeout","SharedArrayBuffer","Atomics","eval","Function","tools"];
text(absent.every(k => typeof globalThis[k] === "undefined"));
try { Object.prototype.polluted = 1; } catch (e) { text(e instanceof TypeError); }
return [(await codedb) === codedb, codedb.then === undefined, codedb[Symbol.iterator] === undefined,
    Object.isFrozen(codedb), Object.getPrototypeOf(codedb) === null, (async()=>{}).constructor === undefined];
"#,
        FinishStatus::Completed,
    );
    assert_eq!(r.items, ["true", "true", "[true,true,true,true,true,true]"]);
}

#[test]
fn root_settlement_ignores_unawaited_calls_and_closes_before_final_formatting() {
    let vm = ChildVm::start(
        "slow(); return {toJSON() { read(); return 'done'; }}",
        RuntimeLimits::default(),
    );
    vm.call("slow");
    assert_eq!(vm.finish(FinishStatus::Completed).items, [r#""done""#]);
    let vm = ChildVm::start(
        "slow(); Promise.resolve().then(() => read()); return 'done'",
        RuntimeLimits::default(),
    );
    vm.call("slow");
    assert_eq!(vm.finish(FinishStatus::Completed).items, ["done"]);
}

#[test]
fn fatal_output_limit_is_aggregate_byte_aware_and_cannot_be_caught() {
    for limits in [
        RuntimeLimits {
            max_emitted_items: 1,
            ..Default::default()
        },
        RuntimeLimits {
            max_emitted_bytes: 3,
            ..Default::default()
        },
    ] {
        let vm = ChildVm::start(
            "store('x',1); text('é'); try {console.log('é')} catch {}; return 1",
            limits,
        );
        let r = vm.finish(FinishStatus::Failed);
        assert_eq!(r.items, ["é"]);
        assert!(r.console.is_empty());
        assert_eq!(r.error.unwrap().code, "output_limit");
    }
}

#[test]
fn reader_rejects_oversized_input_and_truncated_frames() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            for data in [
                vec![b'x'; MAX_IPC_FRAME_BYTES + 1],
                b"{\"type\":\"pause_deadline\"}".to_vec(),
            ] {
                let mut reader = tokio::io::BufReader::new(data.as_slice());
                assert!(read_frame::<_, HostToHelper>(&mut reader).await.is_err());
            }
        });
}

#[test]
fn pause_does_not_grant_cpu_time_and_does_not_reset_the_budget() {
    let mut vm = ChildVm::start(
        "read(); while(true) {}",
        RuntimeLimits {
            timeout_ms: 200,
            ..Default::default()
        },
    );
    vm.call("read");
    vm.send(HostToHelper::PauseDeadline);
    assert!(vm.finish(FinishStatus::TimedOut).duration_ms < 1500);

    let mut vm = ChildVm::start(
        "await read()",
        RuntimeLimits {
            timeout_ms: 800,
            ..Default::default()
        },
    );
    vm.call("read");
    thread::sleep(Duration::from_millis(500));
    vm.send(HostToHelper::PauseDeadline);
    thread::sleep(Duration::from_millis(850));
    let resumed = Instant::now();
    vm.send(HostToHelper::ResumeDeadline);
    vm.finish(FinishStatus::TimedOut);
    assert!(
        resumed.elapsed() < Duration::from_millis(650),
        "resume restored a fresh budget"
    );
}

#[test]
fn rejected_discovery_and_non_json_arguments_are_local_to_the_caller() {
    let mut vm = ChildVm::start(
        r#"
const cycle = {}; cycle.self = cycle;
try { await read(cycle); } catch { text("no frame"); }
try { await api("unknown"); } catch(e) { return e.message; }
"#,
        RuntimeLimits::default(),
    );
    let HelperToHost::DiscoveryCall { call_id, args } = vm.next() else {
        panic!("not discovery");
    };
    assert_eq!(args, [json!("unknown")]);
    vm.send(HostToHelper::DiscoveryResult {
        call_id,
        outcome: DiscoveryOutcome::Err {
            message: "no match".into(),
        },
    });
    assert_eq!(
        vm.finish(FinishStatus::Completed).items,
        ["no frame", "no match"]
    );
}

#[test]
fn json_escaping_cannot_overflow_the_terminal_frame() {
    let r = run(
        r#"text("partial"); store("seed", 2); text("\x01".repeat(1_500_000))"#,
        FinishStatus::Failed,
    );
    assert_eq!(r.items, ["partial"]);
    assert_eq!(r.error.unwrap().code, "output_limit");
}
