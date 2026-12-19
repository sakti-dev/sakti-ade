//! All repeatable writes check the grant under the same IMMEDIATE lock as
//! their effect and receipt. No write lock crosses an await or Git call.
use super::{Grant, Role, Session, bounded, exact, typed};
use crate::{db, lifecycle_contract::SliceDeclaration};
use rusqlite::{
    Connection, Error, OptionalExtension, Result, Transaction, TransactionBehavior, params,
};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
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
        #[cfg(test)]
        Role::Plan { .. } => json!(["plan"]),
        Role::Worker {
            mission,
            build,
            round,
            attempt,
            ..
        } => json!(["worker", mission, build, round, attempt]),
        _ => {
            return Err(Error::InvalidQuery);
        }
    };
    let key = json!({"scope":scope,"arguments":args}).to_string();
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
            #[cfg(test)]
            Role::Plan { projects, .. } => missions(&tx, projects, args["mission_id"].as_str()),
            _ => Err(Error::InvalidQuery),
        };
    }
    if let Some(saved) = receipt(&tx, &g.operation, name, &key)? {
        return Ok(saved);
    }
    tx.execute_batch("SAVEPOINT toolkit_effect")?;
    let _ = observed;
    let value = match &g.role {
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
        _ => return Err(Error::InvalidQuery),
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

pub(crate) fn missions(
    db: &Connection,
    projects: &[(String, String)],
    target: Option<&str>,
) -> Result<Value> {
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
