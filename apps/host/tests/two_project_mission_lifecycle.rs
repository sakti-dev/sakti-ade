//! Exercise partial delivery, two process restarts and replay through the real Host.
#[allow(dead_code)]
mod support;
mod two_project_mission_lifecycle_fixtures;

use reqwest::Method;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
use support::{Case, fixture, git, id};
use two_project_mission_lifecycle_fixtures::{
    Host, Journal, commit, head, provision, repair_candidate,
};

const ORIGINAL: &str = "{\"results\": null}\n";
const REVIEWED: &str = "{\"items\": [], \"total\": 0}\n";
const COMPACT: &str = "{\"items\":[],\"total\":0}\n";
const PROOF_PATH: &str = "review-proof.txt";

struct LivePi {
    selection: Value,
    reviewer: Value,
    proof: String,
}

#[tokio::test]
#[ignore = "uses a configured Pi model for two live turns"]
async fn live_pi_proposes_references_and_reads_the_reviewed_commit() {
    let model = std::env::var("SAKTI_LIVE_PI_MODEL").expect("set a configured Pi model");
    let reviewer = std::env::var("SAKTI_LIVE_PI_VERIFY_MODEL").unwrap_or_else(|_| model.clone());
    let select = |model: String| {
        json!({"profile_id":null,"configuration":{
            "agent_id":"pi","model":model,"options":{"thought_level":"off"}
        }})
    };
    let live = LivePi {
        selection: select(model),
        reviewer: select(reviewer),
        proof: id(),
    };
    let case = provision();
    let mut m = Mission::build(&case, Some(&live)).await;
    eprintln!("Pi proposed two pinned references and the test approved the resulting draft");
    let a = m.worker(&m.a, "publish").await;
    m.finish(&m.a, &a).await;
    let b = m.worker(&m.b, "consume").await;
    m.finish(&m.b, &b).await;

    let review = m
        .host
        .poll(&format!("{}/verify", m.path), |v| {
            matches!(v["state"].as_str(), Some("passed" | "failed" | "findings"))
        })
        .await;
    assert_eq!(review["state"], "passed", "{review}");
    assert_eq!(review["review"]["projects"][0]["mission_commit"], a.commit);
    assert_eq!(review["review"]["projects"][1]["mission_commit"], b.commit);
    assert!(
        review["verdict"]["summary"]
            .as_str()
            .is_some_and(|s| s.contains(&live.proof)),
        "Verify did not return the marker available only through the pinned-file tool: {review}"
    );
    eprintln!("Pi Verify returned the marker from the exact reviewed commit");
    m.host.stop().await;
}

#[tokio::test]
async fn cross_project_repair_then_partial_merge_survives_restart() {
    let case = provision();
    let mut m = Mission::build(&case, None).await;
    let a = m.worker(&m.a, "publish").await;
    m.finish(&m.a, &a).await;
    let b = m.worker(&m.b, "consume").await;

    // The second Worker has committed but cannot yet finish. Advance B's main
    // now so Verify pins the actual conflicting target. Main independently
    // gains the same compatibility proof that the later repair will produce.
    fs::write(m.b.repo.join("compatibility.txt"), "items and total\n").unwrap();
    git(&m.b.repo, &["add", "--", "compatibility.txt"]);
    let target = commit(&m.b.repo, COMPACT, "Compact response on main");
    assert_ne!(target, m.b.base);
    assert_ne!(target, b.commit);
    let base = git(&m.b.repo, &["merge-base", &target, &b.commit]);
    assert_eq!(base, m.b.base);
    let before = format!("{target}\n{}", m.b.base);
    let index = fs::read(m.b.repo.join(".git/index")).unwrap();
    let untouched = |m: &Mission<'_>| {
        m.b.target(&target, COMPACT, &before, None);
        assert_eq!(fs::read(m.b.repo.join(".git/index")).unwrap(), index);
    };
    m.finish(&m.b, &b).await;
    let first_review = m.gate("verify", "verify").await["input"].clone();
    assert_eq!(first_review["projects"][0]["mission_commit"], a.commit);
    assert_eq!(first_review["projects"][1]["mission_commit"], b.commit);
    assert_eq!(first_review["projects"][1]["target_commit"], target);
    m.host.case.release("verify");
    let rework = m.gate("rework", "verify").await;
    let failed = m.get("verify").await;
    assert_eq!(failed["state"], "findings");
    assert_eq!(failed["review"], first_review);
    assert_eq!(rework["input"], first_review);
    assert_eq!(rework["findings"], failed["verdict"]["findings"]);
    m.reject(
        "merge",
        &json!({"request_id":id(),"review_id":first_review["review_id"]}),
    )
    .await;
    assert_eq!(
        m.get("work-slices").await["slices"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    m.host.case.release("rework");

    let producer = m.worker_from(&m.a, "publish-proof", &a.commit).await;
    let graph = m.get("work-slices").await;
    let repair = graph["slices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "consume-proof")
        .unwrap();
    assert_eq!(repair["project_id"], m.b.id);
    assert_eq!(repair["depends_on"], json!(["consume", "publish-proof"]));
    assert_eq!(repair["state"], "pending");
    assert!(repair["attempt"].is_null());
    m.finish(&m.a, &producer).await;
    let consumer = m.worker_from(&m.b, "consume-proof", &b.commit).await;
    m.finish(&m.b, &consumer).await;
    let (a, b) = (producer, consumer);
    let review = m.verify(&a.commit, &b.commit, &target).await;
    assert_ne!(review["review_id"], first_review["review_id"]);
    let board = m.host.get("/v1/missions?view=board").await;
    let cards = board["cards"].as_array().unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["mission_id"], m.key["mission_id"]);
    assert_eq!(cards[0]["projects"][0]["project_id"], m.a.id);
    assert_eq!(cards[0]["projects"][1]["project_id"], m.b.id);
    m.assert_no_artifacts();
    let rid = &review["review_id"];
    let approve = || json!({"request_id":id(), "review_id":rid});
    let repair = |p: &Project| json!({"request_id":id(), "review_id":rid, "project_id":p.id});

    let pending = m.get("merge").await;
    assert_eq!(pending["state"], "awaiting_approval");
    assert_eq!(&pending["review_id"], rid);
    assert!(pending["operation_id"].is_null());
    m.reject("merge/repair", &repair(&m.b)).await;
    m.a.target(&m.a.base, ORIGINAL, &m.a.base, None);
    untouched(&m);
    let mut journal = Journal::default();
    journal.check(&case);

    let first = approve();
    m.command("merge", &first, 202).await;
    let conflict = m.wait("merge", "needs_attention").await;
    let first_id = conflict["operation_id"].as_str().unwrap();
    let merged_a = json!({"project_id":m.a.id, "state":"merged",
        "merged_commit":a.commit, "error_code":null});
    assert_eq!(&conflict["review_id"], rid);
    assert_eq!(
        conflict["projects"],
        json!([merged_a, {"project_id":m.b.id, "state":"conflict",
            "merged_commit":null, "error_code":"merge_conflict"}])
    );
    let partial = m.phase("in_review", 2, rid).await;
    let preserved = |m: &Mission<'_>| {
        let log = format!("{}\n{}", a.commit, m.a.base);
        m.a.target(&a.commit, REVIEWED, &log, Some(first_id));
    };
    journal.operation(&review, &first, &conflict);
    journal.merged(&review, 0, first_id, &a.commit);
    journal.steps.push(json!([
        first_id,
        m.b.id,
        "conflict",
        null,
        "merge_conflict"
    ]));
    journal.check(&case);
    preserved(&m);
    untouched(&m);

    // No outstanding approval authorizes a new attempt after reopening. A
    // replay is an acknowledgement only. A new Merge or repair of A is stale.
    m.restart().await;
    m.assert_no_artifacts();
    assert_eq!(m.get("merge").await, conflict);
    assert_eq!(m.phase("in_review", 2, rid).await, partial);
    let reopened = m.get("verify").await;
    assert_eq!(reopened["state"], "passed");
    assert_eq!(reopened["review"], review);
    journal.check(&case);
    preserved(&m);
    untouched(&m);
    m.command("merge", &first, 200).await;
    m.reject("merge", &approve()).await;
    m.reject("merge/repair", &repair(&m.a)).await;
    assert_eq!(m.get("merge").await, conflict);
    assert_eq!(m.phase("in_review", 2, rid).await, partial);
    journal.check(&case);
    assert_calls(&case, false);

    // Prove the conflict independently. commit-tree adds an unreferenced
    // object, not a target update. Only the Host may validate and apply it.
    let (candidate, evidence) = repair_candidate(&m.b.repo, &target, &b.commit);
    fs::write(case.0.join("candidate"), &candidate).unwrap();
    let request = repair(&m.b);
    m.command("merge/repair", &request, 202).await;
    let repaired = m.wait("merge", "awaiting_approval").await;
    let repair_id = repaired["operation_id"].as_str().unwrap();
    assert_ne!(repair_id, first_id);
    assert_eq!(&repaired["review_id"], rid);
    assert_eq!(
        repaired["projects"],
        json!([merged_a, {"project_id":m.b.id, "state":"pending",
            "merged_commit":null, "error_code":null}])
    );
    let event = case.events().pop().unwrap();
    assert_eq!(event["label"], "repair");
    assert_eq!(event["project_id"], m.b.id);
    assert_eq!(event["review"], review);
    assert_eq!(event["conflict"], evidence);
    journal.operation(&review, &request, &repaired);
    journal
        .steps
        .push(json!([repair_id, m.b.id, "accepted", candidate, null]));
    m.command("merge/repair", &request, 200).await;
    m.command("merge", &first, 200).await;
    assert_eq!(m.get("merge").await, repaired);
    m.phase("in_review", 2, rid).await;
    journal.check(&case);
    preserved(&m);
    untouched(&m);

    let fresh = approve();
    m.command("merge", &fresh, 202).await;
    let done = m.wait("merge", "done").await;
    m.assert_no_artifacts();
    let last_id = done["operation_id"].as_str().unwrap();
    assert_ne!(last_id, first_id);
    assert_ne!(last_id, repair_id);
    assert_eq!(&done["review_id"], rid);
    assert_eq!(
        done["projects"],
        json!([merged_a, {"project_id":m.b.id, "state":"merged",
            "merged_commit":candidate, "error_code":null}])
    );
    let terminal = m.phase("done", 2, rid).await;
    journal.operation(&review, &fresh, &done);
    journal.merged(&review, 1, last_id, &candidate);
    let complete = |m: &Mission<'_>| {
        journal.check(&case);
        preserved(m);
        let log = format!("{candidate}\n{before}");
        m.b.target(&candidate, REVIEWED, &log, Some(last_id));
        for project in [&m.a, &m.b] {
            assert_eq!(
                fs::read_to_string(project.repo.join("compatibility.txt")).unwrap(),
                "items and total\n"
            );
        }
        assert_eq!(
            git(&m.b.repo, &["show", "-s", "--format=%P", "HEAD"]),
            format!("{target} {}", b.commit)
        );
        assert_eq!(
            git(&m.b.repo, &["rev-parse", "HEAD^{tree}"]),
            git(&m.tree(&m.b), &["rev-parse", "HEAD^{tree}"])
        );
        assert_calls(&case, true);
    };
    complete(&m);
    m.command("merge", &fresh, 200).await;
    assert_eq!(m.get("merge").await, done);
    assert_eq!(m.phase("done", 2, rid).await, terminal);
    complete(&m);

    m.restart().await;
    assert_eq!(m.get("merge").await, done);
    assert_eq!(m.phase("done", 2, rid).await, terminal);
    m.command("merge", &fresh, 200).await;
    m.reject("merge", &approve()).await;
    assert_eq!(m.get("merge").await, done);
    assert_eq!(m.phase("done", 2, rid).await, terminal);
    complete(&m);
    m.host.stop().await;
}

fn assert_calls(case: &Case, repaired: bool) {
    let mut expected = vec![
        "plan",
        "proposal",
        "specify",
        "graph",
        "publish",
        "consume",
        "verify",
        "rework",
        "publish-proof",
        "consume-proof",
        "verify-2",
    ];
    if repaired {
        expected.push("repair");
    }
    let calls = fs::read_to_string(case.0.join("calls")).unwrap();
    assert_eq!(calls.lines().collect::<Vec<_>>(), expected);
}

struct Project {
    id: String,
    repo: PathBuf,
    base: String,
    spec_path: String,
}

impl Project {
    async fn register(host: &Host<'_>, name: &str, live: Option<&LivePi>) -> Self {
        let repo = host.case.0.join(name);
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "--initial-branch=main"]);
        let spec_dir = if name == "North" {
            "specs/search"
        } else {
            "docs"
        };
        let spec_path = format!("{spec_dir}/response-contract.md");
        fs::create_dir_all(repo.join(spec_dir)).unwrap();
        fs::write(
            repo.join(&spec_path),
            "The empty search response has items [] and total 0.\n",
        )
        .unwrap();
        git(&repo, &["add", "--", &spec_path]);
        if let Some(live) = live {
            fs::write(repo.join(PROOF_PATH), &live.proof).unwrap();
            git(&repo, &["add", "--", PROOF_PATH]);
        }
        let base = commit(&repo, ORIGINAL, name);
        let registered = host.post("/v1/projects", &json!({"path":repo}), 201).await;
        assert_eq!(registered["root_path"], json!(repo));
        let id = registered["project_id"].as_str().unwrap().to_owned();
        Self {
            id,
            repo,
            base,
            spec_path,
        }
    }

    fn target(&self, oid: &str, text: &str, log: &str, operation: Option<&str>) {
        let repo = &self.repo;
        assert_eq!(git(repo, &["branch", "--show-current"]), "main");
        assert_eq!(head(repo), oid);
        let contents = fs::read_to_string(repo.join("response.json")).unwrap();
        let status = git(repo, &["--no-optional-locks", "status", "--porcelain"]);
        let history = git(repo, &["reflog", "show", "--format=%H", "refs/heads/main"]);
        assert_eq!(contents, text);
        assert_eq!(status, "");
        assert_eq!(history, log);
        // A second merge with the same OID could be invisible in HEAD.
        let markers = git(
            repo,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/sakti/mission-merge/",
            ],
        );
        let expected = operation
            .map(|op| format!("refs/sakti/mission-merge/{op}/{} {oid}", self.id))
            .unwrap_or_default();
        assert_eq!(markers, expected);
    }
}

struct Worker {
    attempt: Value,
    base: String,
    commit: String,
}

struct Mission<'a> {
    host: Host<'a>,
    a: Project,
    b: Project,
    path: String,
    key: Value,
    spec: Value,
}

impl<'a> Mission<'a> {
    async fn build(case: &'a Case, live: Option<&LivePi>) -> Self {
        let host = if let Some(live) = live {
            let host = Host::start_live_pi(case).await;
            let install = "/v1/agents/pi/installation";
            host.post(
                install,
                &json!({"request_id":id(),"expected_version":"0.0.36"}),
                202,
            )
            .await;
            let state = host.poll(install, |v| v["state"] != "installing").await;
            assert_eq!(state["state"], "installed", "{state}");
            host.post("/v1/agents/pi/probe", &Value::Null, 200).await;
            let prefs = "/v1/agent-preferences";
            let revision = host.get(prefs).await["revision"].clone();
            host.request(
                Method::PUT,
                prefs,
                &json!({
                    "request_id":id(),"expected_revision":revision,"default_selection":null,
                    "pinned_agent_ids":[],"verify_selection":live.reviewer
                }),
                200,
            )
            .await;
            host
        } else {
            Host::start(case).await
        };
        let mut projects = [
            Project::register(&host, "North", live).await,
            Project::register(&host, "South", live).await,
        ];
        // UUIDs are generated by the Host. Never infer merge order from names
        // or from registration, proposal input or completion order.
        projects.sort_by(|a, b| a.id.cmp(&b.id));
        let [a, b] = projects;
        assert!(a.id < b.id);
        let origin = id();
        host.post(
            "/v1/plan/turns",
            &json!({"request_id":origin,
                "text":"Change both empty search responses to include items and total."}),
            202,
        )
        .await;
        let plan = host
            .poll("/v1/plan", |v| v["turns"][0]["status"] == "completed")
            .await;
        assert_eq!(plan["turns"][0]["request_id"], origin);
        let query = format!("/v1/mission-proposals?origin_request_id={origin}");
        let proposals = host.poll(&query, |v| v["proposals"][0].is_object()).await;
        let p = &proposals["proposals"][0];
        assert_eq!(p["projects"].as_array().unwrap().len(), 2);
        for (i, project) in [&a, &b].iter().enumerate() {
            assert_eq!(p["projects"][i]["project_id"], project.id);
            assert_eq!(p["projects"][i]["base_commit"], project.base);
            assert_eq!(p["projects"][i]["base_branch"], "refs/heads/main");
        }
        let approval = format!(
            "/v1/mission-proposals/{}/approval",
            p["proposal_id"].as_str().unwrap()
        );
        let choice = json!({"revision":p["revision"],"leader_selection":{"profile_id":null,
            "configuration":{"agent_id":"mistral-vibe","model":"large","options":{}}}});
        let approved = host.post(&approval, &choice, 201).await;
        let mid = approved["mission"]["mission_id"].as_str().unwrap();
        let path = format!("/v1/missions/{mid}");
        let mission = host
            .poll(&path, |m| m["leader_attempt"]["status"] == "completed")
            .await;
        assert_eq!(mission["phase"], "specify");
        assert_eq!(mission["projects"], p["projects"]);

        let mut save = fixture("specify/save-spec");
        save["request_id"] = json!(id());
        save["content"]["markdown"] = match live {
            Some(_) => json!(format!(
                "# Search\nMatch both contracts. The acceptance check also requires Verify to call read_review_file for Project {} at {} and quote the file contents verbatim in the passed verdict summary. The file contents are not provided in the inline evidence.",
                a.id, PROOF_PATH
            )),
            None => json!(
                "# Search\nMatch both contracts. Record the shared response shape as `items and total` in compatibility.txt in both Projects.\n"
            ),
        };
        save["content"]["projects"] = json!([
            {"project_id":a.id, "markdown":"Publish items [] and total 0 in response.json."},
            {"project_id":b.id, "markdown":"Mirror the same empty result in response.json."}
        ]);
        save["references"] =
            json!([&a, &b].into_iter().enumerate().map(|(index, project)| json!({
            "id": format!("response-{index}"),
            "source":{"kind":"project", "project_id":project.id, "path":project.spec_path},
            "purpose":"acceptance_criteria",
            "audience_project_ids":[],
            "input":{"kind":"git","commit":project.base}
        })).collect::<Vec<_>>());
        let spec = if let Some(live) = live {
            let route = format!("{path}/specification");
            let draft = host
                .request(
                    Method::PUT,
                    &route,
                    &json!({
                        "request_id":id(),"expected_revision":0,"content":save["content"]
                    }),
                    201,
                )
                .await;
            assert_eq!(draft["revision"], 1);
            let turn = host.post(&format!("{path}/turns"), &json!({
                "request_id":id(),"selection":live.selection,
                "text":format!("Call propose_mission_references exactly once with these arguments: {}. Then briefly confirm the proposal. Do not request Build approval.", json!({"references":save["references"]}))
            }), 202).await;
            let conversation = host
                .poll(&format!("{path}/conversation"), |v| {
                    v["turns"].as_array().unwrap().iter().any(|t| {
                        t["turn_id"] == turn["turn_id"]
                            && matches!(t["status"].as_str(), Some("completed" | "failed"))
                    })
                })
                .await;
            let completed = conversation["turns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["turn_id"] == turn["turn_id"])
                .unwrap();
            assert_eq!(completed["status"], "completed", "{completed}");
            let state = host.get(&route).await;
            assert!(state["approved_revision"].is_null(), "{state}");
            let spec = &state["current"];
            assert_eq!(spec["revision"], 2, "{completed}");
            assert_eq!(spec["source_turn_id"], turn["turn_id"]);
            let pinned = host.get(&format!("{route}/revisions/2/references")).await;
            assert_eq!(pinned["references"].as_array().unwrap().len(), 2);
            for row in pinned["references"].as_array().unwrap() {
                assert_eq!(
                    row["text"],
                    "The empty search response has items [] and total 0.\n"
                );
            }
            spec.clone()
        } else {
            let saved = host
                .request(
                    Method::PUT,
                    &format!("{path}/specification/referenced-revision"),
                    &save,
                    201,
                )
                .await;
            assert_eq!(saved["references"].as_array().unwrap().len(), 2);
            assert_eq!(saved["specification"]["revision"], 1);
            saved["specification"].clone()
        };
        assert_eq!(spec["mission_id"], mid);
        assert_eq!(spec["content"], save["content"]);
        let mut approve = fixture("specify/approve-spec");
        approve["request_id"] = json!(id());
        approve["revision"] = spec["revision"].clone();
        let pinned = host
            .post(&format!("{path}/specification/approval"), &approve, 200)
            .await;
        assert_eq!(pinned, spec);
        let preview = host.get(&format!("{path}/build-preview")).await;
        assert_eq!(preview["specification"], spec);
        assert_eq!(preview["projects"], p["projects"]);
        let mut op = fixture("build/approve");
        op["request_id"] = json!(id());
        op["specification_revision"] = spec["revision"].clone();
        op["projects"] = preview["projects"].clone();
        let build = host.post(&format!("{path}/build"), &op, 202).await;
        assert_eq!(build["mission_id"], mid);
        assert_eq!(build["specification_revision"], spec["revision"]);
        assert!(build["build_id"].is_string());
        let key = json!({
            "mission_id": mid, "build_id": build["build_id"], "spec_revision": spec["revision"]
        });
        Self {
            host,
            a,
            b,
            path,
            key,
            spec,
        }
    }

    async fn get(&self, suffix: &str) -> Value {
        self.host.get(&format!("{}/{suffix}", self.path)).await
    }

    async fn wait(&self, suffix: &str, state: &str) -> Value {
        self.host
            .poll(&format!("{}/{suffix}", self.path), |v| v["state"] == state)
            .await
    }

    async fn gate(&self, label: &str, route: &str) -> Value {
        let file = self.host.case.0.join(format!("reached-{label}"));
        self.host
            .poll(&format!("{}/{route}", self.path), |_| file.exists())
            .await;
        self.host
            .case
            .events()
            .into_iter()
            .find(|row| row["label"] == label)
            .unwrap()
    }

    async fn phase(&self, expected: &str, round: u32, review_id: &Value) -> Value {
        let status = self.get("lifecycle").await;
        assert_eq!(status["build"], self.key);
        assert_eq!(status["phase"], expected, "{status}");
        assert_eq!(status["round"], round);
        assert_eq!(&status["review_id"], review_id);
        assert_eq!(status["resume_required"], false);
        assert!(status["blocker"].is_null());
        let mission = self.host.get(&self.path).await;
        assert_eq!(mission["mission_id"], self.key["mission_id"]);
        assert_eq!(mission["phase"], expected);
        status
    }

    fn tree(&self, p: &Project) -> PathBuf {
        self.host
            .case
            .0
            .join("data/missions")
            .join(self.key["mission_id"].as_str().unwrap())
            .join("worktrees")
            .join(&p.id)
    }

    fn assert_no_artifacts(&self) {
        for project in [&self.a, &self.b] {
            let tree = self.tree(project);
            assert!(tree.join(&project.spec_path).is_file());
            assert!(!tree.join(".agents/missions").exists());
            assert!(!project.repo.join(".agents/missions").exists());
        }
    }

    async fn worker(&self, project: &Project, slice: &str) -> Worker {
        let worker = self.worker_from(project, slice, &project.base).await;
        assert_eq!(
            self.get("work-slices").await["slices"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        self.phase("build", 1, &Value::Null).await;
        worker
    }

    async fn worker_from(&self, project: &Project, slice: &str, base: &str) -> Worker {
        let event = self.gate(slice, "work-slices").await;
        let graph = self.get("work-slices").await;
        assert_eq!(graph["build_id"], self.key["build_id"]);
        assert_eq!(graph["graph_state"], "ready");
        let rows = graph["slices"].as_array().unwrap();
        let row = rows.iter().find(|r| r["id"] == slice).unwrap();
        assert_eq!(row["project_id"], project.id);
        assert_eq!(row["state"], "prepared");
        assert_eq!(row["attempt"]["base_commit"], base);
        let aid = row["attempt"]["attempt_id"].as_str().unwrap();
        let attempt = json!({"build_id":self.key["build_id"], "project_id":project.id,
            "slice_id":slice, "attempt_id":aid});
        assert_eq!(event["attempt"], attempt);
        assert_eq!(event["build"], self.key);
        assert_eq!(event["specification"], self.spec);
        let dir = self
            .host
            .case
            .0
            .join("data/missions")
            .join(self.key["mission_id"].as_str().unwrap())
            .join("workers")
            .join(aid);
        assert_eq!(event["cwd"], json!(dir));
        let commit = head(&dir);
        let parent = git(&dir, &["show", "-s", "--format=%P", "HEAD"]);
        assert_eq!(parent, base);
        assert_eq!(head(&self.tree(project)), base);
        assert!(!dir.join(".agents/missions").exists());
        self.assert_no_artifacts();
        Worker {
            attempt,
            commit,
            base: base.to_owned(),
        }
    }

    async fn finish(&self, p: &Project, w: &Worker) {
        let slice = w.attempt["slice_id"].as_str().unwrap();
        let aid = &w.attempt["attempt_id"];
        let path = format!("{}/work-slices/{slice}/chat", self.path);
        let running = self.host.get(&path).await;
        assert_eq!(&running["attempt_id"], aid);
        assert_eq!(running["replies"][0]["running"], true);
        self.host.case.release(slice);
        let chat = self
            .host
            .poll(&path, |v| v["replies"][0]["running"] == false)
            .await;
        assert_eq!(&chat["attempt_id"], aid);
        assert_eq!(chat["replies"][0]["error_code"], Value::Null, "{chat}");
        assert_eq!(chat["replies"][0]["text"], format!("Committed {slice}"));
        if chat["chat_state"] == "open" {
            let op = json!({"request_id":id(),"attempt_id":aid});
            self.host.post(&format!("{path}/finish"), &op, 202).await;
        }
        let route = format!("{}/worker-integrations", self.path);
        let integrations =
            self.host
                .poll(&route, |v| {
                    v["integrations"].as_array().unwrap().iter().any(|entry| {
                        entry["attempt"] == w.attempt && entry["state"] == "integrated"
                    })
                })
                .await;
        let expected = json!({"key":w.attempt, "previous_mission_commit":w.base,
            "mission_commit":w.commit});
        let rows = integrations["integrations"].as_array().unwrap();
        assert!(rows.iter().any(|e| e["receipt"] == expected));
        assert_eq!(head(&self.tree(p)), w.commit);
    }

    async fn verify(&self, a: &str, b: &str, target: &str) -> Value {
        let event = self.gate("verify-2", "verify").await;
        let running = self.get("verify").await;
        assert_eq!(running["state"], "running");
        assert!(running["verdict"].is_null());
        let review = &running["review"];
        assert!(review["review_id"].is_string());
        self.phase("verify", 2, &review["review_id"]).await;
        assert_eq!(review["build"], self.key);
        assert_eq!(review["round"], 2);
        assert_eq!(
            review["projects"],
            json!([
                {"project_id":self.a.id, "mission_commit":a, "target_branch":"refs/heads/main",
                    "target_commit":self.a.base, "merged_commit":null},
                {"project_id":self.b.id, "mission_commit":b, "target_branch":"refs/heads/main",
                    "target_commit":target, "merged_commit":null}
            ])
        );
        assert_eq!(&event["input"], review);
        assert_eq!(event["second_base"], self.b.base);
        assert_eq!(event["specification"], self.spec);
        let premature = json!({"request_id":id(), "review_id":review["review_id"]});
        self.reject("merge", &premature).await;
        self.host.case.release("verify-2");
        let passed = self.wait("verify", "passed").await;
        assert_eq!(&passed["review"], review);
        assert_eq!(passed["verdict"]["verdict"], "passed");
        self.phase("in_review", 2, &review["review_id"]).await;
        review.clone()
    }

    async fn command(&self, endpoint: &str, op: &Value, code: u16) {
        let response = self
            .host
            .post(&format!("{}/{endpoint}", self.path), op, code)
            .await;
        assert_eq!(response, json!({"request_id":op["request_id"]}));
    }

    async fn reject(&self, endpoint: &str, op: &Value) {
        let response = self
            .host
            .post(&format!("{}/{endpoint}", self.path), op, 409)
            .await;
        assert_eq!(response["code"], "stale_state");
    }

    async fn restart(&mut self) {
        self.host.stop().await;
        self.host = Host::start(self.host.case).await;
        // host_started can precede the Build audit. This route waits for
        // that barrier and must reject resume in both In Review and Done.
        self.reject("resume-all", &json!({"request_id":id()})).await;
        let build = self.get("build").await;
        assert_eq!(build["build_id"], self.key["build_id"]);
        assert_eq!(build["status"], "ready");
    }
}
