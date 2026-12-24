//! Real Host HTTP, SQLite migrations, supervisor and private Pi bridge.
//! Only the remote model/CLI is replaced by an observable local RPC peer.
#[allow(dead_code)]
mod agent_toolkits_fixtures;
#[allow(dead_code)]
mod support;

use agent_toolkits_fixtures::Host;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};
use support::{Case, id};

const LIST: &str = "/v1/workspace/recovery";
const POST: &str = "/v1/workspace/recovery/resume-all";
const MODEL_A: &str = "local/a";
const MODEL_B: &str = "local/b";

// A saved session carries an observable unique ID. No network, real credentials,
// provider SDK or Node dependency in the peer; the Host owns grant enforcement.
const PEER: &str = r#"
import json, os, socket, sys, uuid
from pathlib import Path
base=Path(__file__).resolve().parent
def send(v): print(json.dumps(v),flush=True)
def bridge(method,params):
    with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as sock:
        sock.connect(os.environ['SAKTI_LIFECYCLE_SOCKET'])
        with sock.makefile('rwb',buffering=0) as io:
            def tx(**v): io.write((json.dumps(dict(jsonrpc='2.0',**v))+'\n').encode())
            tx(id=1,method='initialize',params={'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'sakti-pi','version':'1'}})
            assert 'result' in json.loads(io.readline())
            tx(method='notifications/initialized')
            tx(id=2,method=method,params=params)
            return json.loads(io.readline())['result']
models=[{'provider':'local','id':n,'name':'Fixture '+n} for n in ('a','b')]
if '--version' in sys.argv:
    print('0.99.0');sys.exit(0)
if '--system-prompt' in sys.argv:
    assert Path.cwd().name=='plan-cwd'
    assert '--no-builtin-tools' in sys.argv and '--no-context-files' in sys.argv
    session=Path(sys.argv[sys.argv.index('--session')+1])
    old=[json.loads(l) for l in session.read_text().splitlines()] if session.exists() else []
    restored=bool(old)
    sid=old[0]['id'] if old else str(uuid.uuid4())
    history=old or [{'type':'session','version':3,'id':sid,'cwd':str(Path.cwd())}]
model=models[0]
for line in sys.stdin:
    r=json.loads(line); method=r['type']; data={}
    if method=='get_available_models':data={'models':models}
    elif method=='set_auto_retry':assert r['enabled'] is True
    elif method=='set_auto_compaction':assert r['enabled'] is True
    elif method=='set_model':model=next(m for m in models if m['id']==r['modelId'])
    elif method=='get_state':
        if (base/'preoffer-stop').exists():sys.exit(7)
        assert [x['name'] for x in bridge('tools/list',{})['tools']]==['sakti_codemode']
        bridge('_sakti/ready',{'names':['sakti_codemode']})
        data={'model':model,'sessionId':sid,'sessionFile':str(session),'pendingMessageCount':0,
              'isStreaming':False,'isCompacting':False,'autoCompactionEnabled':True}
    elif method=='get_session_stats': data={'sessionId':sid}
    elif method=='prompt':
        msg=r['message']
        with (base/'captain-log').open('a') as f:f.write(json.dumps([sid,restored,model['id'],msg])+'\n')
        data={'disposition':'started'}
    elif method=='abort': sys.exit(0)
    else:raise AssertionError(r)
    send({'type':'response','id':r['id'],'command':method,'success':True,'data':data})
    if method=='prompt':
        if 'wait until stopped' in msg and 'follow-up' not in msg:
            continue
        if (base/'scope-check').exists():
            script=(base/'scope-check').read_text()
            send({'type':'tool_execution_start','toolName':'sakti_codemode'})
            result=bridge('tools/call',{'name':'sakti_codemode','arguments':{'label':'Check current project scope','code':script}})
            assert result['structuredContent']['status']=='completed',result
            with (base/'tool-runs').open('a') as f:f.write('run\n')
            send({'type':'tool_execution_end','toolName':'sakti_codemode'})
        if (base/'stage-proposal').exists():
            script="""const list = await project.list({});
const proposal = {
    brief: {title:'One proposal',objective:'Review one change',constraints:[],
            acceptance_criteria:['One'],exploration_ids:['baab0bc6-7445-40d0-bf1a-b37fc8ca6b15']},
    projects: [{project_id:list.projects[0].project_id,base_branch:'refs/heads/main'}],
};
const rejected = await mission.propose(proposal);
if (rejected.code !== 'precondition_failed' ||
    rejected.reason !== "brief.exploration_ids accepts only the Exploration ID recorded for this Captain turn. If you have a worker_id, child_run_id, or attempt_id, summarize that Worker's findings in the brief and retry with exploration_ids: [].") {
    throw Error(JSON.stringify(rejected));
}
proposal.brief.exploration_ids = [];
const result = await mission.propose(proposal);
if (!result.staged) throw Error(JSON.stringify(result));
return 'proposal staged';"""
            send({'type':'tool_execution_start','toolName':'sakti_codemode'})
            result=bridge('tools/call',{'name':'sakti_codemode','arguments':{'label':'Stage one proposal','code':script}})
            assert result['structuredContent']['status']=='completed',result
            send({'type':'tool_execution_end','toolName':'sakti_codemode'})
        # Recorded Pi 1.11.0 wire order: the failed attempt settles before the retry is announced.
        if (base/'retry-exhaust').exists():
            fail={'role':'assistant','provider':'local','model':model['id'],'stopReason':'error',
                  'content':[],'errorMessage':'524 status code (no body)'}
            for attempt in (1,2):
                send({'type':'message_end','message':fail})
                send({'type':'turn_end'})
                send({'type':'agent_end'})
                send({'type':'auto_retry_start','attempt':attempt,'maxAttempts':3,'delayMs':100,
                      'errorMessage':'524 status code (no body)'})
            send({'type':'message_end','message':fail})
            send({'type':'turn_end'})
            send({'type':'agent_end'})
            send({'type':'auto_retry_end','success':False,'attempt':3,
                  'finalError':'524 status code (no body)'})
            send({'type':'agent_settled'})
            continue
        failed=(base/'retry-524').exists()
        if failed:
            send({'type':'message_end','message':{'role':'assistant','provider':'local','model':model['id'],
                  'stopReason':'error','content':[],'errorMessage':'524 status code (no body)'}})
            send({'type':'turn_end'})
            send({'type':'agent_end'})
            send({'type':'auto_retry_start','attempt':1,'maxAttempts':3,'delayMs':150,
                  'errorMessage':'524 status code (no body)'})
        response='ack '+model['id']
        ans={'role':'assistant','provider':'local','model':model['id'],'stopReason':'stop','content':[{'type':'text','text':response}]}
        for entry in ({'role':'user','content':[{'type':'text','text':msg}]},ans):
            history.append({'type':'message','id':f'{len(history):08x}','parentId':history[-1].get('id'),'message':entry})
        session.write_text(''.join(json.dumps(item)+'\n' for item in history))
        send({'type':'message_end','message':ans})
        send({'type':'agent_end'})
        if failed:
            send({'type':'auto_retry_end','success':True,'attempt':1})
        send({'type':'agent_settled'})
"#;
fn install(case: &Case) {
    let e = case.0.join("onboarding-pi-peer");
    fs::write(
        &e,
        format!(
            "#!{}\n{}",
            fs::read_link(case.0.join("python3")).unwrap().display(),
            PEER
        ),
    )
    .unwrap();
    fs::set_permissions(e, fs::Permissions::from_mode(0o700)).unwrap();
    let p = case.0.join(".pi/agent");
    fs::create_dir_all(&p).unwrap();
    fs::write(p.join("models.json"), json!({"providers": {"local": {"baseUrl": "http://127.0.0.1:1/v1",
        "api": "openai-completions", "apiKey": "fixture-only", "models": [{"id": "a", "name": "Fixture a"}, {"id": "b", "name": "Fixture b"}]}}}).to_string()).unwrap();
}
async fn send(host: &Host, model: &str, text: &str) -> Value {
    scoped(host, model, text, &[]).await
}
async fn scoped(host: &Host, model: &str, text: &str, projects: &[&Value]) -> Value {
    let key = id();
    host.post("/v1/plan/turns", &json!({"request_id": key, "text": text, "project_ids": projects,
        "agent_selection": {"profile_id": null, "configuration": {"agent_id": "pi", "model": model, "options": {}}}}), 202).await;
    host.poll("/v1/plan", |s| {
        s["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["request_id"] == key && t["status"] != "running")
    })
    .await["turns"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone()
}
fn log(case: &Case) -> Vec<Value> {
    fs::read_to_string(case.0.join("captain-log"))
        .unwrap_or_default()
        .lines()
        .map(|r| serde_json::from_str(r).unwrap())
        .collect()
}
#[tokio::test]
async fn captain_can_list_workers_before_any_are_launched() {
    let case = Case::new();
    install(&case);
    fs::write(
        case.0.join("scope-check"),
        r#"const page = await worker.list({});
if (!Array.isArray(page.workers) || page.workers.length !== 0) {
    throw Error("expected an empty Worker page: " + JSON.stringify(page));
}
return text(page);"#,
    )
    .unwrap();
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    assert_eq!(
        send(&host, MODEL_A, "Any workers running?").await["status"],
        "completed"
    );
    assert_eq!(
        fs::read_to_string(case.0.join("tool-runs")).unwrap(),
        "run\n"
    );
    host.stop().await;
}
#[tokio::test]
async fn stop_targets_only_the_running_captain_turn_and_releases_admission() {
    let case = Case::new();
    install(&case);
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    let key = id();
    host.post("/v1/plan/turns", &json!({"request_id": key, "text": "wait until stopped", "project_ids": [],
        "agent_selection": {"profile_id": null, "configuration": {"agent_id": "pi", "model": MODEL_A, "options": {}}}}), 202).await;
    host.poll("/v1/plan", |s| {
        s["turns"][0]["status"] == "running" && !log(&case).is_empty()
    })
    .await;
    host.post(&format!("/v1/plan/turns/{}/stop", id()), &json!({}), 202)
        .await;
    assert_eq!(host.get("/v1/plan").await["turns"][0]["status"], "running");
    host.post(&format!("/v1/plan/turns/{key}/stop"), &json!({}), 202)
        .await;
    host.poll("/v1/plan", |s| s["turns"][0]["status"] == "interrupted")
        .await;
    assert_eq!(
        send(&host, MODEL_A, "follow-up").await["status"],
        "completed"
    );
    host.stop().await;
}

#[tokio::test]
async fn pi_524_after_a_tool_result_retries_inside_one_logical_turn() {
    let case = Case::new();
    install(&case);
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    fs::write(case.0.join("scope-check"), "return 'read once';").unwrap();
    fs::write(case.0.join("retry-524"), "").unwrap();
    let turn = send(&host, MODEL_A, "read once then answer").await;
    assert_eq!(turn["status"], "completed", "{turn}");
    assert_eq!(turn["assistant_text"], "ack a");
    // One prompt and one tool execution: the retry belongs to the same logical turn.
    assert_eq!(log(&case).len(), 1, "{:?}", log(&case));
    assert_eq!(
        fs::read_to_string(case.0.join("tool-runs")).unwrap(),
        "run\n"
    );
    let frames = host.get("/v1/chat-stream/plan/captain").await["events"].clone();
    let frames = frames.as_array().unwrap();
    assert!(
        frames
            .iter()
            .all(|frame| frame["turn_id"] == turn["request_id"])
    );
    let waiting = frames
        .iter()
        .position(|frame| frame["event"]["type"] == "retry_waiting")
        .expect("retry progress");
    assert_eq!(
        frames[waiting]["event"],
        json!({"type": "retry_waiting", "owner": "provider", "attempt": 1, "limit": 3, "delay_ms": 150})
    );
    let finished = frames
        .iter()
        .position(|frame| frame["event"]["type"] == "retry_finished")
        .expect("retry progress cleared");
    let answer = frames
        .iter()
        .position(|frame| {
            frame["event"]["type"] == "text_delta" && frame["event"]["delta"] == "ack a"
        })
        .expect("recovered answer");
    assert!(waiting < finished && finished < answer);
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame["event"]["type"] == "retry_waiting")
            .count(),
        1
    );
    host.stop().await;
}

#[tokio::test]
async fn pi_exhausted_retries_settle_once_with_the_native_provider_cause() {
    let case = Case::new();
    install(&case);
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    fs::write(case.0.join("retry-exhaust"), "").unwrap();
    let turn = send(&host, MODEL_A, "fail after retrying").await;
    assert_eq!(turn["status"], "failed", "{turn}");
    assert_eq!(turn["error_code"], "harness_failed", "{turn}");
    assert_eq!(log(&case).len(), 1, "{:?}", log(&case));
    let frames = host.get("/v1/chat-stream/plan/captain").await["events"].clone();
    let frames = frames.as_array().unwrap();
    let attempts: Vec<_> = frames
        .iter()
        .filter(|frame| frame["event"]["type"] == "retry_waiting")
        .map(|frame| frame["event"]["attempt"].clone())
        .collect();
    assert_eq!(attempts, [json!(1), json!(2)]);
    let finished = frames
        .iter()
        .rposition(|frame| frame["event"]["type"] == "retry_finished")
        .expect("progress cleared");
    let terminal = frames
        .iter()
        .position(|frame| frame["event"]["type"] == "turn_finished")
        .expect("terminal outcome");
    assert!(finished < terminal);
    assert_eq!(frames[terminal]["event"]["status"], "failed");
    assert_eq!(frames[terminal]["event"]["error"], "provider_failed");
    assert!(
        frames[terminal]["event"]["error_detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("524")),
        "{}",
        frames[terminal]["event"]
    );
    host.stop().await;
}

#[tokio::test]
async fn zero_project_reopen_and_a_b_a_never_resume_an_old_boundary() {
    let case = Case::new();
    install(&case);
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    assert_eq!(
        send(&host, MODEL_A, "choose red").await["status"],
        "completed"
    );
    host.stop().await;
    let host = Host::start(&case).await;
    assert_eq!(send(&host, MODEL_A, "next").await["status"], "completed");
    assert_eq!(
        send(&host, MODEL_B, "decide blue").await["status"],
        "completed"
    );
    assert_eq!(
        send(&host, MODEL_A, "latest decision?").await["status"],
        "completed"
    );
    let sent = log(&case);
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0][0], sent[1][0]);
    assert_eq!(sent[1][1], true);
    assert_eq!(sent[1][3], "next");
    assert_eq!(sent[2][1], false);
    assert_eq!(sent[3][1], false);
    assert_ne!(sent[3][0], sent[0][0]);
    assert!(sent[3][3].as_str().unwrap().contains("decide blue"));
    assert!(host.get(LIST).await["items"].as_array().unwrap().is_empty());
    host.stop().await;
}
#[tokio::test]
async fn explicit_exact_pi_continuation_is_owned_once_even_after_reopen() {
    let case = Case::new();
    install(&case);
    case.repositories();
    let host = Host::start(&case).await;
    host.post("/v1/projects", &json!({"path": case.0.join("API")}), 201)
        .await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    fs::write(case.0.join("stage-proposal"), "").unwrap();
    fs::write(case.0.join("preoffer-stop"), "").unwrap();
    let turn = send(&host, MODEL_A, "one logical exchange").await;
    assert_ne!(turn["status"], "completed");
    let rows = host.get(LIST).await;
    let r = &rows["items"][0];
    assert_eq!(r["state"], "resumable", "{rows}");
    assert_eq!(r["scope"], "captain");
    assert_ne!(r["mission_id"], "captain");
    assert_eq!(r["attempt_id"], turn["request_id"]);
    host.stop().await;
    fs::remove_file(case.0.join("preoffer-stop")).unwrap();
    let host = Host::start(&case).await;
    assert_eq!(host.get(LIST).await, rows);
    assert!(log(&case).is_empty());
    let target =
        json!({"scope": "captain", "mission_id": r["mission_id"], "attempt_id": r["attempt_id"]});
    let onboarding = json!({"scope": "onboarding", "mission_id": id(), "attempt_id": id()});
    let leader = json!({"scope": "leader", "mission_id": id(), "attempt_id": id()});
    let a = json!({"request_id": id(), "items": [leader, target, onboarding]});
    let b = json!({"request_id": id(), "items": [target]});
    let (ra, rb) = tokio::join!(host.post(POST, &a, 200), host.post(POST, &b, 200));
    let items = ra["results"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert!(
        items
            .windows(2)
            .all(|p| p[0]["mission_id"].as_str() < p[1]["mission_id"].as_str())
    );
    assert!(
        items
            .iter()
            .filter(|r| r["scope"] != "captain")
            .all(|r| r["outcome"] == "stale")
    );
    let captain = items.iter().find(|r| r["scope"] == "captain").unwrap();
    let mut outcomes = [
        captain["outcome"].as_str().unwrap(),
        rb["results"][0]["outcome"].as_str().unwrap(),
    ];
    outcomes.sort();
    assert_eq!(outcomes, ["resumed", "stale"]);
    assert_eq!(host.post(POST, &a, 200).await, ra);
    assert_eq!(host.post(POST, &b, 200).await, rb);
    let saved = host
        .poll("/v1/plan", |s| s["turns"][0]["status"] == "completed")
        .await;
    assert_eq!(saved["turns"].as_array().unwrap().len(), 1);
    assert_eq!(saved["turns"][0]["request_id"], turn["request_id"]);
    let runtime_operation = saved["turns"][0]["runtime_operation_id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(runtime_operation).is_ok());
    assert_ne!(Some(runtime_operation), turn["request_id"].as_str());
    assert_eq!(saved["turns"][0]["user_text"], "one logical exchange");
    assert_eq!(log(&case).len(), 1);
    use reylo::sqlx::{self, Connection as _, SqliteConnection, sqlite::SqliteConnectOptions};
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(case.database())
            .read_only(true),
    )
    .await
    .unwrap();
    let decisions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM toolkit_plan_decisions WHERE request_id=?")
            .bind(turn["request_id"].as_str().unwrap())
            .fetch_one(&mut db)
            .await
            .unwrap();
    assert_eq!(
        decisions, 1,
        "one logical proposal, not one per workspace request"
    );
    host.stop().await;
}

#[tokio::test]
async fn narrower_project_set_replaces_the_session_and_denies_expired_project_authority() {
    let case = Case::new();
    install(&case);
    case.repositories();
    let host = Host::start(&case).await;
    assert_eq!(
        host.post("/v1/agents/pi/probe", &Value::Null, 200).await["status"],
        "ready"
    );
    let api = host
        .post("/v1/projects", &json!({"path": case.0.join("API")}), 201)
        .await;
    let desktop = host
        .post(
            "/v1/projects",
            &json!({"path": case.0.join("Desktop")}),
            201,
        )
        .await;
    let both = [&api["project_id"], &desktop["project_id"]];
    fs::write(case.0.join("scope-check"), "if((await project.list({})).projects.length!==2) throw Error('expected both');return 'ok';").unwrap();
    assert_eq!(
        scoped(&host, MODEL_A, "both-private-decision", &both).await["status"],
        "completed"
    );
    let script = r#"const projects=(await project.list({})).projects;
if(projects.length!==1 || projects[0].name!=="API")throw Error("stale mounts");
let denied=false;try{await read({path:DESKTOP});}catch{denied=true;}
if(!denied)throw Error("expired checkout readable");return "only API";"#;
    fs::write(
        case.0.join("scope-check"),
        script.replace(
            "DESKTOP",
            &json!(case.0.join("Desktop/source.txt")).to_string(),
        ),
    )
    .unwrap();
    assert_eq!(
        scoped(&host, MODEL_A, "just API", &[&api["project_id"]]).await["status"],
        "completed"
    );
    let sent = log(&case);
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0][0], sent[1][0]);
    assert!(
        !sent[1][3]
            .as_str()
            .unwrap()
            .contains("both-private-decision")
    );
    host.stop().await;
}
