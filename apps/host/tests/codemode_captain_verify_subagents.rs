//! Wave 3: real helper, real Git and durable SQLite. The only substituted
//! boundary is the child provider (it executes the assigned JS in the real VM).
#![allow(
    dead_code,
    unused_imports,
    reason = "Standalone integration mounts Host modules"
)]
#[path = "../src/agents/mod.rs"]
mod agents;
#[path = "../src/missions/build/mod.rs"]
mod builds;
mod host_database_fixture;
use host_database_fixture::db;
#[path = "../src/harnesses/mod.rs"]
mod harnesses;
#[path = "../src/missions/contract/mod.rs"]
mod lifecycle_contract;
#[path = "../src/missions/verify/mod.rs"]
mod mission_verify;
#[path = "../src/plan/mod.rs"]
mod plan;
#[path = "../src/projects/mod.rs"]
mod projects;
#[path = "../src/missions/work_slices/mod.rs"]
mod work_slices;
#[path = "../src/workers/execution/mod.rs"]
mod worker_execution;
#[path = "../src/workers/contract/mod.rs"]
mod worker_runtime_contract;
use db::activity::Scope;
use harnesses::{
    catalog,
    toolkits::{
        codemode::{port::*, roles::CodemodeRole, supervisor::*},
        workspace::paths::{PathPolicy, ProjectMount},
    },
};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use sakti_protocol::{
    AgentSelection, CodemodeScriptStatus, PlanTurn, ProjectSnapshot, ProposalInput,
};
use sakti_runtime_contract::{RunCompletion, RunEvent, RunPort, RunPurpose, RunRequest};
use serde_json::{Value, json};
use std::{
    fs,
    future::Future,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    pin::Pin,
    process::Command,
    sync::{Arc, OnceLock},
};
use tokio::sync::{Barrier, watch};
use uuid::Uuid;

// Share the four-slot helper budget; don't starve the two children with
// concurrent parent suites. A barrier (not timing) proves parallel admission.
static SUITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    host: harnesses::Harnesses,
    sup: Supervisor,
    turn: PlanTurn,
}
fn git(root: &Path, args: &[&str]) -> String {
    let r = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(r.status.success(), "{args:?} {:?}", r.stderr);
    String::from_utf8(r.stdout).unwrap().trim().to_owned()
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn selection() -> AgentSelection {
    serde_json::from_value(
        json!({"configuration":{"agent_id":"pi","model":null,"options":{}},"profile_id":null}),
    )
    .unwrap()
}
impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("host");
        let repo = dir.path().join("repo");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("note.txt"), "frozen rock\n").unwrap();
        git(&repo, &["add", "note.txt"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=A",
                "-c",
                "user.email=a@localhost",
                "commit",
                "-qm",
                "baseline",
            ],
        );
        host_database_fixture::migrate(&root).await;
        let mut db = db::connect_sqlite(&root.join("host.sqlite3"), db::Policy::Delivery)
            .await
            .unwrap();
        let turn_id = id();
        sqlx::query(
            "INSERT INTO plan_turns(request_id,status,user_text) VALUES(?1,'running','hello')",
        )
        .bind(&turn_id)
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO plan_answer_selections(request_id,selection_json,configured,explicit) VALUES(?1,?2,1,1)",
        )
        .bind(&turn_id)
        .bind(serde_json::to_string(&selection()).unwrap())
        .execute(&mut db)
        .await
        .unwrap();
        let turn=serde_json::from_value(json!({"request_id":turn_id,"status":"running","user_text":"hello","assistant_text":"","error_code":null})).unwrap();
        let host = harnesses::open(&root).unwrap();
        let helper = std::env::var_os("SAKTI_CODEMODE_HELPER_BIN")
            .map(PathBuf::from)
            .or_else(|| {
                let exe = std::env::current_exe().ok()?;
                let p = exe.parent()?.parent()?.join("sakti-codemode-helper");
                p.exists().then_some(p)
            })
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/debug/sakti-codemode-helper")
            });
        let sup = Supervisor::with_helper_bin(
            &root,
            &helper.canonicalize().expect("Build the real helper first"),
        )
        .unwrap();
        Self {
            dir,
            root,
            repo,
            host,
            sup,
            turn,
        }
    }
    async fn db(&self) -> SqliteConnection {
        db::connect_sqlite(&self.root.join("host.sqlite3"), db::Policy::Delivery)
            .await
            .unwrap()
    }
    fn captain(&self, capture: Arc<OnceLock<Option<ProposalInput>>>) -> CodemodePortConfig {
        plan::codemode::captain_config(
            &self.host,
            &self.turn,
            ProjectSnapshot { projects: vec![] },
            selection(),
            |v| {
                !v.brief.title.trim().is_empty()
                    && !v.brief.acceptance_criteria.is_empty()
                    && v.projects.len() == 1
            },
            self.sup.clone(),
            capture,
        )
    }
    async fn run(&self, cfg: &CodemodePortConfig, code: &str) -> String {
        let (_keep, stop) = watch::channel(false);
        let out = self
            .sup
            .execute(cfg.context(), json!({"code":code,"timeout_ms":20000}), stop)
            .await
            .unwrap();
        assert_eq!(
            out.status,
            CodemodeScriptStatus::Completed,
            "{}",
            out.model_text
        );
        out.model_text
    }
    fn request(&self, turn: &str) -> RunRequest {
        RunRequest {
            attempt_id: turn.into(),
            data_dir: self.root.clone(),
            cwd: self.root.join("plan-cwd"),
            selection: selection(),
            purpose: RunPurpose::Plan,
            instructions: "Captain base".into(),
            history: vec![],
            prompt: "hello".into(),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn captain_discovers_projects_and_stages_one_validated_proposal() {
    let _suite = SUITE.lock().await;
    let f = Fixture::new().await;
    let result: Arc<OnceLock<Option<ProposalInput>>> = Arc::default();
    let cfg = f.captain(result.clone());
    let a = f.dir.path().join("new");
    let b = f.dir.path().join("cloned");
    let script=r#"
const docs=await api("project");
if (!docs.includes("project.register") || (await project.list({})).projects.length!==0) throw Error("scope");
const init=await project.init({destination:INIT,name:"new"});
const clone=await project.clone({destination:CLONE,url:"https://invalid.example/project.git"});
if (!init.pending_confirmation || !clone.pending_confirmation) throw Error("missing confirmation");
const p=await project.register({path:REPO});
const opened=await project.open({project:p.name});
if (opened.project_id!==p.project_id || !Array.isArray(opened.branches) || !opened.branches.includes("refs/heads/main")) throw Error("open");
const listed=await project.list({});
if (listed.projects.length!==1 || !listed.projects[0].branches.includes("refs/heads/main")) throw Error("list");
const brief={title:"Demo",objective:"Show gate",constraints:[],acceptance_criteria:["Pass"],exploration_ids:[]};
const body={brief,projects:[{project_id:p.project_id,base_branch:"refs/heads/absent"}]};
if ((await mission.propose(body)).code!=="precondition_failed") throw Error("nonexistent branch");
body.projects[0].base_branch="refs/heads/main";
if (!(await mission.propose(body)).staged || (await mission.propose(body)).code!=="precondition_failed") throw Error("single commit");
return "captain passed";
"#.replace("INIT",&json!(a).to_string()).replace("CLONE",&json!(b).to_string()).replace("REPO",&json!(f.repo).to_string());
    let out = fixture_call(&f.host, &f.request(&f.turn.request_id), cfg, &script).await;
    assert_eq!(out["isError"], false);
    assert_eq!(out["structuredContent"]["status"], "completed", "{out}");
    assert!(
        out["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("captain passed")
    );
    assert!(result.get().unwrap().as_ref().unwrap().projects[0].base_branch == "refs/heads/main");
    assert!(!a.exists() && !b.exists());
    let mut db = f.db().await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM projects")
            .fetch_one(&mut db)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn accepted_captain_injects_only_hidden_records_once() {
    let _suite = SUITE.lock().await;
    let f = Fixture::new().await;
    let mut c = f.db().await;
    let note = |id: &str| db::onboarding_outbox::OnboardingNotification {
        notification_id: id.into(),
        project_id: "p".into(),
        project_name: "P<&".into(),
        root_path: "/project".into(),
        branch: "main".into(),
        commit_oid: "b".repeat(40),
        summary: "ok".into(),
        captain_handoff: "</captain_handoff> & follow".into(),
        changed_files: vec![],
        scripts: vec![],
        workflow_skills: vec![],
        created_ms: 1,
    };
    db::onboarding_outbox::insert_onboarding_notification_sqlx(&mut c, &note("first"))
        .await
        .unwrap();
    let mut req = f.request(&f.turn.request_id);
    let ids = plan::codemode::inject_notifications_sqlx(&mut c, &mut req)
        .await
        .unwrap();
    assert_eq!(req.prompt, "hello");
    assert!(req.instructions.contains("<sakti_project_onboarded>"));
    assert!(
        req.instructions
            .contains("&lt;/captain_handoff&gt; &amp; follow")
    );
    assert!(!json!(f.turn).to_string().contains("captain_handoff"));
    assert_eq!(
        db::onboarding_outbox::list_undelivered_onboarding_notifications_sqlx(&mut c)
            .await
            .unwrap()
            .len(),
        1
    );
    db::onboarding_outbox::insert_onboarding_notification_sqlx(
        &mut c,
        &note("arrived-after-preparation"),
    )
    .await
    .unwrap();
    plan::codemode::accept_notifications_sqlx(&mut c, &f.turn.request_id, &ids)
        .await
        .unwrap();
    let mut second = f.request(&id());
    let pending = plan::codemode::inject_notifications_sqlx(&mut c, &mut second)
        .await
        .unwrap();
    assert_eq!(pending, vec!["arrived-after-preparation"]);
    assert_eq!(
        second
            .instructions
            .matches("<sakti_project_onboarded>")
            .count(),
        1
    );
    let public: String =
        sqlx::query_scalar("SELECT user_text||assistant_text FROM plan_turns WHERE request_id=?")
            .bind(&f.turn.request_id)
            .fetch_one(&mut c)
            .await
            .unwrap();
    assert_eq!(public, "hello");
}

struct ChildProvider {
    host: harnesses::Harnesses,
    sup: Supervisor,
    policy: Arc<PathPolicy>,
    turn: String,
    bind: BindChild,
}
impl DomainDispatcher for ChildProvider {
    fn docs(&self, _: CodemodeRole) -> Vec<harnesses::toolkits::codemode::declarations::ToolDoc> {
        use harnesses::toolkits::codemode::catalog::{doc, object};
        vec![doc(
            "subagent.run",
            Some("subagent"),
            "Launch a fixture child.",
            "",
            "{preset:'explore',task:'Read source'}",
            object("preset:s task:s paths?:s[] provider?:s model?:s"),
            json!({}),
        )]
    }
    fn names(&self, _: CodemodeRole) -> Vec<String> {
        vec!["subagent.run".into()]
    }
    fn dispatch<'a>(
        &'a self,
        _: CodemodeRole,
        _: &'a str,
        a: Value,
        stop: watch::Receiver<bool>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>> {
        Box::pin(run_child(
            &self.host,
            &self.sup,
            Scope::Plan,
            &self.turn,
            selection(),
            &self.policy,
            a,
            stop,
            self.bind.clone(),
        ))
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_children_obey_external_roots_and_have_durable_activity() {
    let _suite = SUITE.lock().await;
    let f = Fixture::new().await;
    let mut cfg = f.captain(Arc::default());
    let ext = f.dir.path().join("external");
    fs::create_dir(&ext).unwrap();
    fs::write(ext.join("read.txt"), "child evidence").unwrap();
    let home = f.dir.path().join("home");
    fs::create_dir_all(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/key"), "private").unwrap();
    Arc::make_mut(&mut cfg.policy).home_dir = Some(home.clone());
    let exe = f.root.join("codex-fixture");
    fs::write(&exe, "#!/bin/sh\nexit 99\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let meta = fs::metadata(&exe).unwrap();
    let probes = f.root.join("harnesses/codex");
    fs::create_dir_all(&probes).unwrap();
    fs::write(
        probes.join("probe.json"),
        json!({
            "executable":exe,"fingerprint":[meta.dev(),meta.ino(),meta.ctime(),meta.ctime_nsec()],
            "descriptor":{"agent_id":"codex","name":"Codex","availability":"available",
                "models":[{"model_id":"fixture-model","name":"Fixture"}],"options":[]}
        })
        .to_string(),
    )
    .unwrap();
    let catalog = f.run(&cfg, "return text(await provider.list({}));").await;
    assert!(
        catalog.contains("fixture-model") && catalog.contains("codex"),
        "{catalog}"
    );
    let barrier = Arc::new(Barrier::new(2));
    let external = json!(ext.join("read.txt")).to_string();
    let deny = json!(home.join(".ssh/key")).to_string();
    let bind: BindChild = Arc::new(move |_, _, _, child| {
        let barrier = barrier.clone();
        let ctx = child.context();
        let sup = child.supervisor.clone();
        let path = external.clone();
        let deny = deny.clone();
        let run: RunPort = Arc::new(move |req, tx, cancel| {
            let (ctx, sup, barrier, path, deny) = (
                ctx.clone(),
                sup.clone(),
                barrier.clone(),
                path.clone(),
                deny.clone(),
            );
            Box::pin(async move {
                assert!(req.history.is_empty());
                if ctx.policy.role == CodemodeRole::SubagentExplore {
                    assert_eq!(req.selection.configuration.agent_id, "codex");
                    assert_eq!(
                        req.selection.configuration.model.as_deref(),
                        Some("fixture-model")
                    );
                } else {
                    assert_eq!(req.selection.configuration.agent_id, "pi");
                }
                barrier.wait().await;
                if ctx.policy.role == CodemodeRole::SubagentExplore {
                    // The sibling can finish first. The parent must still wait
                    // for Explore after its original script budget has elapsed.
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                let code = if ctx.policy.role == CodemodeRole::SubagentExplore {
                    r#"if (typeof globalThis.subagent !== "undefined" || typeof globalThis.edit !== "undefined" || typeof globalThis.tools !== "undefined") throw Error("nested");
                    let rejected=false;try{await read({path:DENY});}catch{rejected=true;}
                    if (!rejected) throw Error("secret allowed"); return (await read({path:EXTERNAL})).content;"#.replace("EXTERNAL",&path).replace("DENY",&deny)
                } else {
                    r#"if (typeof globalThis.read !== "undefined" || typeof globalThis.subagent !== "undefined" || typeof globalThis.tools !== "undefined") throw Error("extra authority"); return "general reasoning";"#.into()
                };
                let out = sup
                    .execute(ctx, json!({"code":code}), cancel)
                    .await
                    .unwrap();
                assert_eq!(
                    out.status,
                    CodemodeScriptStatus::Completed,
                    "{}",
                    out.model_text
                );
                tx.send(RunEvent::TextDelta(out.model_text)).await.unwrap();
                Ok(RunCompletion {
                    provider_session_id: None,
                })
            })
        });
        run
    });
    cfg.domain = Some(Arc::new(ChildProvider {
        host: f.host.clone(),
        sup: f.sup.clone(),
        policy: cfg.policy.clone(),
        turn: f.turn.request_id.clone(),
        bind,
    }));
    let missing = f
        .run(
            &cfg,
            r#"try {
        await subagent.run({preset:"explore",task:"must not run",provider:"codex"});
    } catch (error) { return String(error); }
    return "unexpected child";"#,
        )
        .await;
    assert!(missing.contains("provider_and_model_required"), "{missing}");
    let js=r#"const [x,y]=await Promise.all([subagent.run({preset:"explore",task:"inspect",provider:"codex",model:"fixture-model",paths:[EXT]}),subagent.run({preset:"general",task:"reason"})]);
    if (!x.summary.includes("child evidence")||!y.summary.includes("general reasoning")||x.provider!=="codex"||x.model!=="fixture-model"||x.child_run_id===y.child_run_id||x.truncated||y.truncated) throw Error("child failures");return "parallel complete";"#.replace("EXT",&json!(ext).to_string());
    let (_keep, stop) = watch::channel(false);
    let result = f
        .sup
        .execute(cfg.context(), json!({"code":js,"timeout_ms":2000}), stop)
        .await
        .unwrap();
    assert_eq!(
        result.status,
        CodemodeScriptStatus::Completed,
        "{}",
        result.model_text
    );
    assert!(result.model_text.contains("parallel complete"));

    let mut c = f.db().await;
    sqlx::query("INSERT INTO agents_disabled VALUES('codex')")
        .execute(&mut c)
        .await
        .unwrap();
    let rejected = f.run(&cfg, r#"try {
        await subagent.run({preset:"explore",task:"must not run",provider:"codex",model:"fixture-model"});
    } catch (error) { return String(error); }
    return "unexpected child";"#).await;
    assert!(rejected.contains("provider_disabled"), "{rejected}");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM subagent_runs WHERE status='completed' AND parent_ordinal IS NOT NULL",
        )
        .fetch_one(&mut c)
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM codemode_runs WHERE scope='subagent' AND status='completed'",
        )
        .fetch_one(&mut c)
        .await
        .unwrap(),
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(DISTINCT parallel_group) FROM conversation_tool_calls WHERE scope='plan' AND name='subagent.run'",
        )
        .fetch_one(&mut c)
        .await
        .unwrap(),
        1
    );
    let (_keep, rx) = watch::channel(false);
    let secret = run_codemode_subagent(
        &f.host,
        &f.sup,
        Scope::Plan,
        &f.turn.request_id,
        selection(),
        &cfg.policy,
        json!({"preset":"explore","task":"secret","paths":[home.join(".ssh")]}),
        rx,
    )
    .await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM subagent_runs")
            .fetch_one(&mut c)
            .await
            .unwrap(),
        2,
        "invalid selections never reserve a child"
    );
    sqlx::query("DELETE FROM agents_disabled WHERE agent_id='codex'")
        .execute(&mut c)
        .await
        .unwrap();
    let database = f.root.join("host.sqlite3");
    f.host.set_ws_publisher(Arc::new(move |_, _, _, event| {
        if matches!(event, sakti_protocol::CodemodeWsEvent::SubagentUpdated { run, .. }
            if run.title == "Disable before dispatch" && run.status == sakti_protocol::ToolStatus::Running)
        {
            tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(async {
                let mut conn = db::connect_sqlite(&database, db::Policy::Delivery).await.unwrap();
                sqlx::query("INSERT INTO agents_disabled VALUES('codex')")
                    .execute(&mut conn).await.unwrap();
            }));
        }
    }));
    let disabled_after_reserve = f
        .run(
            &cfg,
            r#"try {
        await subagent.run({preset:"explore",title:"Disable before dispatch",task:"must not start",
            provider:"codex",model:"fixture-model"});
    } catch (error) { return String(error); }
    return "unexpected child";"#,
        )
        .await;
    assert!(
        disabled_after_reserve.contains("provider_disabled"),
        "{disabled_after_reserve}"
    );
    let blocked: (String, String) = sqlx::query_as(
        "SELECT s.status,x.state FROM subagent_runs s JOIN subagent_attempts x ON x.child_id=s.id
         WHERE s.title='Disable before dispatch'",
    )
    .fetch_one(&mut c)
    .await
    .unwrap();
    assert_eq!(blocked, ("interrupted".into(), "cancelled".into()));
    assert!(secret.unwrap_err().contains("denied"));
    let mut denied = (*cfg.policy).clone();
    denied.role = CodemodeRole::SubagentExplore;
    let (_keep, rx) = watch::channel(false);
    assert!(
        run_codemode_subagent(
            &f.host,
            &f.sup,
            Scope::Subagent,
            "child",
            selection(),
            &denied,
            json!({"preset":"general","task":"nest"}),
            rx
        )
        .await
        .unwrap_err()
        .contains("nested")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn verify_inspects_exact_pin_and_rejects_uninspected_or_invalid_verdict() {
    let _suite = SUITE.lock().await;
    let f = Fixture::new().await;
    let oid = git(&f.repo, &["rev-parse", "HEAD"]);
    fs::write(f.repo.join("note.txt"), "dirty ignored\n").unwrap();
    let p = id();
    let run = id();
    let input: lifecycle_contract::ReviewInput=serde_json::from_value(json!({"build":{"mission_id":id(),"build_id":id(),"spec_revision":1},
        "review_id":id(),"round":1,"projects":[{"project_id":p,"mission_commit":oid,"target_branch":"refs/heads/main","target_commit":oid,"merged_commit":null}]})).unwrap();
    let mount = ProjectMount {
        project_id: p.clone(),
        name: p,
        worktree_root: f.repo.clone(),
        pinned_commit: Some(oid),
    };
    let (cfg, capture) = mission_verify::codemode::config(
        &f.host,
        f.sup.clone(),
        &run,
        input,
        vec![mount],
        Arc::new(|| Box::pin(async { true })),
    )
    .unwrap();
    let js=r#"
const pass={verdict:"passed",summary:"Pinned implementation checked"};
if ((await verify.submit_verdict(pass)).code!=="precondition_failed") throw Error("early verdict");
for(const n of ["subagent","codedb","git","write","edit","bash","web_fetch","read_review_file","tools"]) if(typeof globalThis[n]!=="undefined")throw Error("extra tool "+n);
let denied=false;try{await read({path:OUT});}catch{denied=true;}if(!denied) throw Error("external allowed");
const commit=await verify.commit({}); if(!commit.oid || !Array.isArray(commit.changed_files)) throw Error("missing commit evidence");
const diff=await verify.diff({}); if(typeof diff.diff !== "string") throw Error("missing diff evidence");
const frozen=await read({path:"note.txt"});if(frozen.content!=="frozen rock") throw Error("unfrozen");
if((await verify.submit_verdict({verdict:"findings",findings:[]})).code!=="precondition_failed")throw Error("bad schema");
if(!(await verify.submit_verdict(pass)).submitted || (await verify.submit_verdict(pass)).code!=="precondition_failed")throw Error("bad gate");
return "checked frozen candidate";
"#.replace("OUT",&json!(f.repo.join("note.txt")).to_string());
    assert!(f.run(&cfg, &js).await.contains("checked frozen candidate"));
    assert!(matches!(
        capture.get(),
        Some(lifecycle_contract::ReviewVerdict::Passed { .. })
    ));
}

#[tokio::test]
async fn renewed_captain_grant_uses_only_its_current_physical_attempt_and_frozen_handoffs() {
    let _suite = SUITE.lock().await;
    let f = Fixture::new().await;
    let mut c = f.db().await;
    let logical = &f.turn.request_id;
    let next = id();
    let selection = serde_json::to_string(&selection()).unwrap();
    // Unknown or superseded grants must not become live even under the same
    // logical UUID, unchanged model and still-running logical turn.
    sqlx::query(
        "INSERT INTO captain_attempts(logical_id,attempt_id,handoffs,registry_revision)
         VALUES(?,?,'[\"one\"]','not-the-current-mount-revision')",
    )
    .bind(logical)
    .bind(&next)
    .execute(&mut c)
    .await
    .unwrap();
    assert!(
        !plan::codemode::grant_current_sqlx(&mut c, logical, &selection)
            .await
            .unwrap()
    );
    assert!(
        !plan::codemode::grant_current_sqlx(&mut c, &next, &selection)
            .await
            .unwrap()
    );
    assert_eq!(
        plan::codemode::frozen_handoff_ids_sqlx(&mut c, &next)
            .await
            .unwrap(),
        vec![String::from("one")]
    );
    assert!(
        plan::codemode::frozen_handoff_ids_sqlx(&mut c, logical)
            .await
            .is_err()
    );
    sqlx::query("INSERT INTO projects VALUES(?1,'API',?2,?3)")
        .bind(id())
        .bind(f.repo.to_str().unwrap())
        .bind(f.repo.join(".git").to_str().unwrap())
        .execute(&mut c)
        .await
        .unwrap();
    assert!(
        !plan::codemode::grant_current_sqlx(&mut c, &next, &selection)
            .await
            .unwrap()
    );
}
