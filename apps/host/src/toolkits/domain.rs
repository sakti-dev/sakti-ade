//! All repeatable writes check the grant under the same IMMEDIATE lock as
//! their effect and receipt. No write lock crosses an await or Git call.
use super::{Grant, Role, Session, bounded, exact, typed};
use crate::{db, lifecycle_contract::SliceDeclaration};
use rusqlite::{
    Connection, Error, OptionalExtension, Result, Transaction, TransactionBehavior, params,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::atomic::Ordering};
use uuid::Uuid;

impl Session {
    pub(super) async fn domain(&mut self, name: &str, args: &Value) -> Option<Value> {
        if !valid(name, args) {
            return None;
        }
        let grant = self.grant.clone();
        let observed = self.observed.clone();
        let (tool, data) = (name.to_owned(), args.clone());
        let value = tokio::task::spawn_blocking(move || run(&grant, &tool, &data, observed))
            .await
            .ok()?
            .ok()?;
        if name == "orchestration_status" && value.get("error").is_none() {
            self.observed = Some(value.clone());
        }
        if name == "complete_task" && value["recorded"] == true {
            self.report = Some(format!(
                "\nWorker completion report (unverified JSON): {args}"
            ));
        }
        Some(value)
    }
}

fn valid(name: &str, a: &Value) -> bool {
    let text = |k: &str, n| bounded(&a[k], n).is_some();
    match name {
        "list_missions" | "orchestration_status" => exact(a, &[]),
        "get_mission" => exact(a, &["mission_id"]) && text("mission_id", 36),
        "explore" => {
            exact(a, &["project_ids", "question"])
                && text("question", 2048)
                && a["project_ids"].as_array().is_some_and(|ids| {
                    let mut seen = BTreeSet::new();
                    (1..=8).contains(&ids.len())
                        && ids
                            .iter()
                            .all(|id| bounded(id, 36).is_some_and(|s| seen.insert(s)))
                })
        }
        "message_worker" => {
            exact(a, &["slice_id", "text"]) && text("slice_id", 64) && text("text", 4096)
        }
        "manage_work_slice" => {
            let Some(m) = a.as_object() else { return false };
            m.keys()
                .all(|k| matches!(k.as_str(), "slice_id" | "action" | "reason" | "subtasks"))
                && text("slice_id", 64)
                && (!m.contains_key("reason") || text("reason", 1024))
                && match a["action"].as_str() {
                    Some("retry" | "cancel") => !m.contains_key("subtasks"),
                    Some("split") => {
                        typed::<Vec<SliceDeclaration>>(&a["subtasks"]).is_some_and(|v| {
                            (1..=64).contains(&v.len()) && a["subtasks"].to_string().len() <= 32768
                        })
                    }
                    _ => false,
                }
        }
        "message_leader" => {
            exact(a, &["kind", "text"])
                && text("text", 4096)
                && matches!(
                    a["kind"].as_str(),
                    Some("question" | "blocker" | "progress")
                )
        }
        "complete_task" => {
            text("report", 4096)
                && (exact(a, &["report"])
                    || (exact(a, &["report", "evidence"])
                        && a["evidence"].as_array().is_some_and(|items| {
                            items.len() <= 8
                                && items.iter().all(|i| {
                                    exact(i, &["check", "result"])
                                        && bounded(&i["check"], 256).is_some()
                                        && bounded(&i["result"], 512).is_some()
                                })
                        })))
                && a.to_string().len() <= 16384
        }
        "update_todos" => {
            exact(a, &["todos"])
                && a["todos"].as_array().is_some_and(|items| {
                    items.len() <= 32
                        && items.iter().all(|i| {
                            exact(i, &["text", "done"])
                                && bounded(&i["text"], 256).is_some()
                                && i["done"].is_boolean()
                        })
                })
        }
        _ => false,
    }
}

fn run(g: &Grant, name: &str, args: &Value, observed: Option<Value>) -> Result<Value> {
    let mut db = db::open(g.root.join("host.sqlite3"), db::Policy::Worker)?;
    // Plan request IDs and Host-generated turn IDs are separate namespaces.
    // Never replay a receipt across roles, generations or Builds.
    let scope = match &g.role {
        Role::Plan { .. } => json!(["plan"]),
        Role::Leader {
            mission, revision, ..
        } => json!(["specify", mission, revision]),
        Role::Worker {
            mission,
            build,
            round,
            attempt,
            ..
        } => json!(["worker", mission, build, round, attempt]),
        Role::Build {
            mission,
            build,
            round,
            ..
        } => json!(["build", mission, build, round]),
        Role::Adjustment(_)
        | Role::BuildRecovery { .. }
        | Role::Verify(_)
        | Role::Rework { .. } => {
            return Err(Error::InvalidQuery);
        }
    };
    let key = json!({"scope":scope,"arguments":args}).to_string();
    // Git evidence is resolved from the original Project pins, without
    // holding a writer lock. Re-authorize before admitting the findings.
    let evidence = if name == "explore" {
        let tx = db.transaction()?;
        if !g.current(&tx)? {
            return Err(Error::InvalidQuery);
        }
        if let Some(saved) = receipt(&tx, &g.operation, name, &key)? {
            return Ok(saved);
        }
        let ids = typed::<Vec<String>>(&args["project_ids"]).ok_or(Error::InvalidQuery)?;
        let (explore, mission) = match &g.role {
            Role::Plan {
                projects, explore, ..
            } if ids.iter().all(|id| projects.iter().any(|(p, _)| p == id)) => (*explore, None),
            Role::Leader {
                mission, explore, ..
            } => (*explore, Some(mission.as_str())),
            Role::Build { mission, ports, .. } => (ports.explore, Some(mission.as_str())),
            _ => return Err(Error::InvalidQuery),
        };
        let result = explore(
            &tx,
            &g.operation,
            mission,
            &ids,
            args["question"].as_str().ok_or(Error::InvalidQuery)?,
        )?;
        tx.commit()?;
        Some((mission, result))
    } else {
        None
    };
    let read = matches!(
        name,
        "orchestration_status" | "list_missions" | "get_mission"
    );
    let tx = db.transaction_with_behavior(if read {
        TransactionBehavior::Deferred
    } else {
        TransactionBehavior::Immediate
    })?;
    if !g.current(&tx)? {
        return Err(Error::InvalidQuery);
    }
    if read {
        return match &g.role {
            Role::Plan { projects, .. } => missions(&tx, projects, args["mission_id"].as_str()),
            Role::Build {
                mission,
                build,
                ports,
                ..
            } => {
                let mut snapshot = (ports.status)(&tx, mission, build)?;
                snapshot["recent"] = Value::Array(recent(&tx, build)?);
                Ok(if snapshot.to_string().len() <= 256 * 1024 {
                    snapshot
                } else {
                    json!({"error":"reply_too_large"})
                })
            }
            _ => Err(Error::InvalidQuery),
        };
    }
    if let Some(saved) = receipt(&tx, &g.operation, name, &key)? {
        return Ok(saved);
    }
    tx.execute_batch("SAVEPOINT toolkit_effect")?;
    let value = if let Some((mission, mut result)) = evidence {
        if result.get("error").is_none() {
            let id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO toolkit_explorations VALUES(?,?,?,?,?)",
                params![id, g.operation, mission, key, result.to_string()],
            )?;
            result["exploration_id"] = json!(id);
        }
        result
    } else {
        match &g.role {
            Role::Worker {
                mission,
                build,
                attempt,
                round,
                ..
            } => {
                let scope = Worker {
                    mission,
                    build,
                    attempt,
                    round: *round,
                    op: &g.operation,
                };
                scope.mutate(&tx, name, args)?
            }
            Role::Build {
                mission,
                build,
                ports,
                ..
            } => {
                let mut now = (ports.status)(&tx, mission, build)?;
                now["recent"] = Value::Array(recent(&tx, build)?);
                if observed.as_ref() != Some(&now) {
                    json!({"error":"stale","next":"orchestration_status"})
                } else if name == "manage_work_slice" {
                    (ports.manage)(&tx, mission, build, args)?
                } else if name == "message_worker" {
                    let target = now["slices"].as_array().and_then(|v| {
                        v.iter().find(|s| {
                            s["id"] == args["slice_id"]
                                && s["retired"] == false
                                && s["integrated"] == false
                        })
                    });
                    if let Some(aid) = target.and_then(|s| s["attempt"]["attempt_id"].as_str()) {
                        (ports.message)(
                            &tx,
                            mission,
                            args["slice_id"].as_str().ok_or(Error::InvalidQuery)?,
                            aid,
                            args["text"].as_str().ok_or(Error::InvalidQuery)?,
                        )?
                    } else {
                        json!({"error":"blocked","reason":"no_current_attempt"})
                    }
                } else {
                    return Err(Error::InvalidQuery);
                }
            }
            _ => return Err(Error::InvalidQuery),
        }
    };
    if value.get("error").is_some() {
        tx.execute_batch("ROLLBACK TO toolkit_effect")?;
    }
    tx.execute_batch("RELEASE toolkit_effect")?;
    tx.execute(
        "INSERT INTO toolkit_receipts VALUES(?,?,?,?)",
        params![g.operation, name, key, value.to_string()],
    )?;
    if g.revoked.load(Ordering::Acquire) {
        return Err(Error::InvalidQuery);
    }
    tx.commit()?;
    Ok(value)
}

fn receipt(db: &Connection, op: &str, name: &str, key: &str) -> Result<Option<Value>> {
    let saved: Option<String> = db
        .query_row(
            "SELECT outcome FROM toolkit_receipts WHERE operation_id=? AND tool=? AND arguments=?",
            params![op, name, key],
            |r| r.get(0),
        )
        .optional()?;
    saved
        .map(|raw| serde_json::from_str(&raw).map_err(|_| Error::InvalidQuery))
        .transpose()
}

fn missions(db: &Connection, projects: &[(String, String)], target: Option<&str>) -> Result<Value> {
    let allowed: Vec<_> = projects.iter().map(|(id, _)| id).collect();
    let mut q=db.prepare(
        "SELECT a.mission_id,a.brief_json,coalesce(s.phase,'specify'),
           (SELECT json_group_array(project_id) FROM mission_members WHERE mission_id=a.mission_id)
         FROM mission_approvals a LEFT JOIN mission_delivery_gate g USING(mission_id)
         LEFT JOIN lifecycle_state s USING(build_id)
         WHERE (?1 IS NULL OR a.mission_id=?1)
           AND EXISTS(SELECT 1 FROM mission_members WHERE mission_id=a.mission_id)
           AND NOT EXISTS(SELECT 1 FROM mission_members m LEFT JOIN projects p USING(project_id)
             WHERE m.mission_id=a.mission_id AND (p.project_id IS NULL OR m.project_id NOT IN (SELECT value FROM json_each(?2))))
         ORDER BY a.sequence DESC LIMIT 32")?;
    let mut rows = q.query(params![target, json!(allowed).to_string()])?;
    let mut found = Vec::new();
    while let Some(r) = rows.next()? {
        let decode = |col| {
            serde_json::from_str::<Value>(&r.get::<_, String>(col)?)
                .map_err(|_| Error::InvalidQuery)
        };
        let brief = decode(1)?;
        let mut item = json!({"mission_id":r.get::<_,String>(0)?,"phase":r.get::<_,String>(2)?,
            "title":brief["title"],"project_ids":decode(3)?});
        if target.is_some() {
            item["brief"] = brief;
            return Ok(if item.to_string().len() <= 32768 {
                item
            } else {
                json!({"error":"reply_too_large"})
            });
        }
        found.push(item);
    }
    if target.is_some() {
        return Err(Error::InvalidQuery);
    }
    Ok(json!({"missions":found}))
}

fn recent(db: &Connection, build: &str) -> Result<Vec<Value>> {
    let mut q=db.prepare(
        "SELECT w.slice_id,w.attempt_id,t.message,t.state,t.error_code,
             (SELECT status FROM worker_chat_messages m WHERE m.attempt_id=w.attempt_id ORDER BY m.seq DESC LIMIT 1),
             (SELECT report FROM toolkit_worker_reports f WHERE f.operation_id=t.source_operation)
         FROM toolkit_leader_turns t JOIN lifecycle_worker_attempts w USING(build_id,attempt_id)
         WHERE t.build_id=? ORDER BY t.seq DESC LIMIT 8")?;
    q.query_map([build], |r| {
        let excerpt = |i| -> Result<Option<String>> {
            Ok(r.get::<_, Option<String>>(i)?
                .map(|s| s.chars().take(512).collect()))
        };
        Ok(
            json!({"slice_id":r.get::<_,String>(0)?,"attempt_id":r.get::<_,String>(1)?,
            "message":excerpt(2)?,"state":r.get::<_,String>(3)?,"blocker":excerpt(4)?,
            "reply_status":excerpt(5)?,"report":excerpt(6)?}),
        )
    })?
    .collect()
}

struct Worker<'a> {
    mission: &'a str,
    build: &'a str,
    attempt: &'a str,
    round: u32,
    op: &'a str,
}

impl Worker<'_> {
    fn mutate(&self, tx: &Transaction<'_>, name: &str, args: &Value) -> Result<Value> {
        match name {
            "message_leader" => {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO toolkit_leader_turns
                     (turn_id,mission_id,build_id,round,source_operation,attempt_id,message,state)
                     VALUES(?,?,?,?,?,?,?,'queued')",
                    params![
                        id,
                        self.mission,
                        self.build,
                        self.round,
                        self.op,
                        self.attempt,
                        args.to_string()
                    ],
                )?;
                Ok(json!({"queued":true,"delivered":false,"turn_id":id}))
            }
            "complete_task" => {
                let n = tx.execute(
                    "INSERT INTO toolkit_worker_reports VALUES(?,?,?)
                     ON CONFLICT(operation_id) DO NOTHING",
                    params![self.op, self.attempt, args.to_string()],
                )?;
                Ok(if n == 1 {
                    json!({"recorded":true,"verificationRequired":true})
                } else {
                    json!({"error":"conflicting_report"})
                })
            }
            "update_todos" => {
                tx.execute("INSERT INTO toolkit_worker_todos VALUES(?,?,?)
                     ON CONFLICT(attempt_id) DO UPDATE SET operation_id=excluded.operation_id,items=excluded.items",
                    params![self.attempt,self.op,args["todos"].to_string()])?;
                Ok(json!({"updated":true}))
            }
            _ => Err(Error::InvalidQuery),
        }
    }
}
