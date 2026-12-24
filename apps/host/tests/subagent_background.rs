//! Black-box background Explore.
//!
//! One scripted Captain turn launches an Explore child in the background and
//! returns before the child finishes. The next Captain turn is accepted while
//! the child is still running, observes it by `worker_id`, and never re-prompts
//! it. Releasing the child produces exactly one durable completion and a report
//! that `worker.read` returns by the same `worker_id`. The last two tests show
//! that a duplicate launch receipt admits one child, and that a crashed Host
//! leaves the Worker visible and unreplayed instead of re-sending its prompt.
//!
//! Only the remote model/CLI is replaced by the local peer in
//! `subagent_background_fixtures`. The Host owns the process, the lifecycle
//! bridge, the Code Mode supervisor, grants, the database and the projection.
#[allow(dead_code)]
mod agent_toolkits_fixtures;
#[allow(dead_code)]
mod support;

use agent_toolkits_fixtures::Host;
use reylo::sqlx::{
    self, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};
use support::{Case, id};

const MODEL: &str = "local/a";
/// The finding the child reports last, after the Host has already returned the
/// background receipt to the parent.
const FINDING: &str =
    "Background finding: the retry budget is spent in dispatch, not in the provider.";
const REPORT: &str = "Trace of the dispatch path (é→✓)\n\nProgress stays in the child transcript.\n\nBackground finding: the retry budget is spent in dispatch, not in the provider.\n\nEnd of report.\n";

/// Two identical launches are one admitted child and one stable receipt.
const LAUNCH: &str = "const tool = {preset:'explore',task:'compare the evidence',title:'Background helper',background:true};\n\
const first = await subagent.run(tool);\n\
if (first.background !== true) throw Error('not background: ' + JSON.stringify(first));\n\
if (first.status !== 'running') throw Error('not running: ' + JSON.stringify(first));\n\
if (typeof first.worker_id !== 'string' || typeof first.child_run_id !== 'string') throw Error('missing identity: ' + JSON.stringify(first));\n\
const again = await subagent.run(tool);\n\
if (again.worker_id !== first.worker_id || again.child_run_id !== first.child_run_id) throw Error('duplicate receipt changed identity: ' + JSON.stringify([first, again]));\n\
if (again.status !== 'running' || again.background !== true) throw Error('duplicate receipt changed state: ' + JSON.stringify(again));\n\
return first;";

fn status_script(worker: &str) -> String {
    format!("const s = await worker.status({{worker_id:'{worker}'}});\nreturn s;")
}

fn report_script(worker: &str) -> String {
    format!(
        "const s = await worker.status({{worker_id:'{worker}'}});\n\
         const r = await worker.read({{worker_id:'{worker}'}});\n\
         return {{status:s, read:r}};"
    )
}

fn install(case: &Case) {
    let peer = case.0.join("onboarding-pi-peer");
    fs::write(
        &peer,
        format!(
            "#!{}\n{}",
            fs::read_link(case.0.join("python3")).unwrap().display(),
            include_str!("subagent_background_fixtures/pi.py")
        ),
    )
    .unwrap();
    fs::set_permissions(peer, fs::Permissions::from_mode(0o700)).unwrap();
    let dir = case.0.join(".pi/agent");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("models.json"),
        json!({"providers":{"local":{"baseUrl":"http://127.0.0.1:1/v1",
            "api":"openai-completions","apiKey":"fixture-only","models":[{"id":"a","name":"A"}]}}})
        .to_string(),
    )
    .unwrap();
    fs::write(case.0.join("child-report"), REPORT).unwrap();
}

async fn probe(host: &Host) {
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
}

/// Submit one Captain turn whose Code Mode body is `script`, and return the
/// value that body returned. A rejected script fails the test with both
/// evidence, never with a friendly assistant sentence.
async fn turn(host: &Host, case: &Case, label: &str, script: &str) -> Value {
    fs::write(case.0.join("script"), script).unwrap();
    let before = scripts(case).len();
    let request = id();
    host.post(
        "/v1/plan/turns",
        &json!({"request_id": request, "text": label,
        "project_ids": [], "agent_selection": {"profile_id": null,
        "configuration": {"agent_id": "pi", "model": MODEL, "options": {}}}}),
        202,
    )
    .await;
    let plan = host
        .poll("/v1/plan", |s| {
            s["turns"].as_array().is_some_and(|turns| {
                turns
                    .iter()
                    .any(|t| t["request_id"] == request && t["status"] != "running")
            })
        })
        .await;
    let served = plan["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["request_id"] == request)
        .unwrap()
        .clone();
    let results = scripts(case);
    assert_eq!(results.len(), before + 1, "one scripted turn: {results:?}");
    let served_result = results.last().unwrap().clone();
    assert_eq!(
        served_result["status"], "completed",
        "the Host rejected the script: {} {}",
        served["assistant_text"], served_result["text"]
    );
    assert_eq!(served["status"], "completed", "{served}");
    object(served_result["text"].as_str().unwrap_or_default())
}

/// The Host prefixes the returned value with its status line.
fn object(text: &str) -> Value {
    let start = text.find('{').unwrap_or_else(|| panic!("no value: {text}"));
    let end = text
        .rfind('}')
        .unwrap_or_else(|| panic!("no value: {text}"));
    serde_json::from_str(&text[start..=end]).unwrap_or_else(|error| panic!("{error}: {text}"))
}

fn scripts(case: &Case) -> Vec<Value> {
    lines(&case.0.join("script-results"))
        .into_iter()
        .map(|line| serde_json::from_str(&line).unwrap())
        .collect()
}

/// One line per provider prompt the Explore child received.
fn offers(case: &Case) -> usize {
    lines(&case.0.join("offered")).len()
}

fn lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

async fn open(case: &Case) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(case.database())
                .read_only(true),
        )
        .await
        .unwrap()
}

struct Run {
    status: String,
    reply: String,
    result: Option<String>,
}

async fn child_run(case: &Case, child: &str) -> Option<Run> {
    let pool = open(case).await;
    let row: Option<(String, String, Option<String>)> =
        sqlx::query_as("SELECT status,reply,result_json FROM subagent_runs WHERE id=?")
            .bind(child)
            .fetch_optional(&pool)
            .await
            .unwrap();
    pool.close().await;
    row.map(|(status, reply, result)| Run {
        status,
        reply,
        result,
    })
}

async fn runs(case: &Case) -> i64 {
    let pool = open(case).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM subagent_runs")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    n
}

struct Attempt {
    state: String,
    reply: String,
    report: Option<String>,
}

async fn attempts(case: &Case, child: &str) -> Vec<Attempt> {
    let pool = open(case).await;
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT state,reply,final_report FROM subagent_attempts WHERE child_id=? ORDER BY attempt_id",
    )
    .bind(child)
    .fetch_all(&pool)
    .await
    .unwrap();
    pool.close().await;
    rows.into_iter()
        .map(|(state, reply, report)| Attempt {
            state,
            reply,
            report,
        })
        .collect()
}

/// One durable completion on the shared child projection.
async fn completions(case: &Case) -> i64 {
    let pool = open(case).await;
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chat_stream_events WHERE scope='subagent'
         AND json_extract(envelope,'$.event.type')='turn_finished'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    n
}

async fn wait_for(case: &Case, child: &str, want: &str) -> Run {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(run) = child_run(case, child).await
            && run.status == want
        {
            return run;
        }
        assert!(Instant::now() < end, "child {child} never reached {want}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// One launch, one admitted child, and the receipt the parent actually saw.
async fn launch(host: &Host, case: &Case) -> (String, String) {
    let receipt = turn(host, case, "Start a background Explore", LAUNCH).await;
    assert_eq!(receipt["background"], json!(true), "{receipt}");
    assert_eq!(receipt["status"], "running", "{receipt}");
    let worker = receipt["worker_id"].as_str().unwrap().to_owned();
    let child = receipt["child_run_id"].as_str().unwrap().to_owned();
    assert_eq!(worker, child, "Explore reuses its run identity: {receipt}");
    // The child is only observable once its prompt was offered, which also
    // proves the receipt did not wait for the provider.
    case.reached("child").await;
    assert_eq!(
        runs(case).await,
        1,
        "the duplicate launch admitted one child"
    );
    assert_eq!(offers(case), 1, "the duplicate launch offered one prompt");
    let run = child_run(case, &child).await.expect("the child is durable");
    assert_eq!(run.status, "running");
    assert!(run.result.is_none(), "nothing settled yet");
    (worker, child)
}

#[tokio::test]
async fn captain_backgrounds_explore_then_reads_it_by_worker_id() {
    assert!(REPORT.contains(FINDING));
    let case = Case::new();
    install(&case);
    case.hold("child");
    let host = Host::start(&case).await;
    probe(&host).await;

    let (worker, child) = launch(&host, &case).await;

    // The originating turn is over, and the next one is accepted while the
    // child is still blocked in its provider.
    let live = turn(
        &host,
        &case,
        "Check the background Worker",
        &status_script(&worker),
    )
    .await;
    assert_eq!(live["worker_id"], json!(worker));
    assert_eq!(live["state"], "running", "{live}");
    assert_eq!(live["active"], json!(true), "{live}");
    assert_eq!(offers(&case), 1, "the follow-up never re-prompts the child");
    assert_eq!(runs(&case).await, 1);

    // Closing the pending report is one durable completion, not a second run.
    case.release("child");
    let done = wait_for(&case, &child, "completed").await;
    assert_eq!(done.reply, REPORT, "the durable report is the final one");
    assert!(done.result.is_some(), "the terminal receipt is durable");

    let seen = turn(
        &host,
        &case,
        "Read the finished Worker",
        &report_script(&worker),
    )
    .await;
    assert_eq!(seen["status"]["worker_id"], json!(worker), "{seen}");
    assert_eq!(seen["status"]["state"], "completed", "{seen}");
    assert_eq!(seen["status"]["active"], json!(false), "{seen}");
    assert_eq!(seen["read"]["worker_id"], json!(worker), "{seen}");
    assert!(seen["read"]["source"].is_string(), "{seen}");
    let text = seen["read"]["text"].as_str().unwrap();
    assert!(text.contains(FINDING), "{text}");
    assert!(text.contains('é') && text.contains('✓'), "{text}");

    let recorded = attempts(&case, &child).await;
    assert_eq!(recorded.len(), 1, "one execution, never a replay");
    assert_eq!(recorded[0].state, "completed");
    assert_eq!(recorded[0].reply, REPORT);
    assert_eq!(
        recorded[0].report.as_deref().unwrap_or(&recorded[0].reply),
        REPORT,
        "the exact report is durable under the attempt"
    );
    assert_eq!(
        completions(&case).await,
        1,
        "one completion on the projection"
    );

    // Reading is not writing: the same page, one attempt, one completion.
    let again = turn(
        &host,
        &case,
        "Read the finished Worker again",
        &report_script(&worker),
    )
    .await;
    assert_eq!(again["read"]["text"].as_str().unwrap(), text);
    assert_eq!(attempts(&case, &child).await.len(), 1);
    assert_eq!(completions(&case).await, 1);
    assert_eq!(offers(&case), 1);
    host.stop().await;
}

#[tokio::test]
async fn a_crashed_host_keeps_the_running_worker_and_never_reoffers_it() {
    let case = Case::new();
    install(&case);
    case.hold("child");
    let host = Host::start(&case).await;
    probe(&host).await;
    let (worker, child) = launch(&host, &case).await;

    // The Host dies while the child is blocked: no shutdown cleanup writes
    // anything for it, so the next start owns the interruption.
    drop(host);
    let host = Host::start(&case).await;

    let interrupted = child_run(&case, &child)
        .await
        .expect("the child is durable");
    assert_eq!(interrupted.status, "interrupted");
    assert!(interrupted.result.is_none(), "no fabricated completion");
    assert_eq!(attempts(&case, &child).await.len(), 1, "no replay attempt");
    assert_eq!(offers(&case), 1, "the restart never re-sent the prompt");

    // An interrupted background child is not an approved prompt replay.
    let recovery = host.get("/v1/workspace/recovery").await;
    assert!(
        recovery["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| { item["scope"] != "subagent" || item["state"] != "resumable" }),
        "{recovery}"
    );

    // Its saved state is still visible by worker_id, and the report it never
    // produced is never invented.
    let seen = turn(
        &host,
        &case,
        "Check the interrupted Worker",
        &status_script(&worker),
    )
    .await;
    assert_eq!(seen["worker_id"], json!(worker), "{seen}");
    assert_eq!(seen["state"], "interrupted", "{seen}");
    assert_eq!(seen["active"], json!(false), "{seen}");
    let read = turn(
        &host,
        &case,
        "Read the interrupted Worker",
        &report_script(&worker),
    )
    .await;
    assert_eq!(read["read"]["worker_id"], json!(worker), "{read}");
    assert!(!read["read"]["text"].as_str().unwrap().contains(FINDING));
    assert_eq!(offers(&case), 1);
    host.stop().await;
}
