//! All repeatable writes check the grant under the same IMMEDIATE lock as
//! their effect and receipt. No write lock crosses an await or Git call.
use super::{Grant, Role, Session, bounded, exact, typed};
use crate::{db, lifecycle_contract::SliceDeclaration};
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use uuid::Uuid;

impl Session {
    pub(super) async fn domain(&mut self, name: &str, args: &Value) -> Option<Value> {
        if !valid(name, args) {
            return None;
        }
        let value = run(&self.grant, name, args, self.observed.clone())
            .await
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

async fn run(g: &Grant, name: &str, args: &Value, observed: Option<Value>) -> sqlx::Result<Value> {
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
            return Err(sqlx::Error::Protocol("Invalid role".into()));
        }
    };
    let key = json!({"scope":scope,"arguments":args}).to_string();
    let read = matches!(
        name,
        "orchestration_status" | "list_missions" | "get_mission"
    );
    if read {
        let mut db = db::connect_sqlite(&g.root.join("host.sqlite3"), db::Policy::Worker).await?;
        let mut tx = db.begin().await?;
        if !g.current_sqlx(&mut tx).await? {
            return Err(sqlx::Error::Protocol("Grant revoked".into()));
        }
        return match &g.role {
            #[cfg(test)]
            Role::Plan { projects, .. } => {
                missions(&mut tx, projects, args["mission_id"].as_str()).await
            }
            _ => Err(sqlx::Error::Protocol("Invalid role".into())),
        };
    }
    let _ = observed;
    db::write_sqlite(
        &g.root.join("host.sqlite3"),
        db::Policy::Worker,
        async |tx| {
            if !g.current_sqlx(&mut *tx).await? {
                return Err(sqlx::Error::Protocol("Grant revoked".into()));
            }
            if let Some(saved) = receipt(&mut *tx, &g.operation, name, &key).await? {
                return Ok(saved);
            }
            let mut effect = tx.begin().await?;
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
                    scope.mutate(&mut effect, name, args).await?
                }
                _ => return Err(sqlx::Error::Protocol("Invalid role".into())),
            };
            if value.get("error").is_some() {
                effect.rollback().await?;
            } else {
                effect.commit().await?;
            }
            sqlx::query("INSERT INTO toolkit_receipts VALUES(?,?,?,?)")
                .bind(&g.operation)
                .bind(name)
                .bind(&key)
                .bind(value.to_string())
                .execute(&mut *tx)
                .await?;
            if g.revoked.load(Ordering::Acquire) {
                return Err(sqlx::Error::Protocol("Grant revoked".into()));
            }
            Ok(value)
        },
    )
    .await
}

async fn receipt(
    db: &mut SqliteConnection,
    op: &str,
    name: &str,
    key: &str,
) -> sqlx::Result<Option<Value>> {
    let saved: Option<String> = sqlx::query_scalar(
        "SELECT outcome FROM toolkit_receipts WHERE operation_id=? AND tool=? AND arguments=?",
    )
    .bind(op)
    .bind(name)
    .bind(key)
    .fetch_optional(db)
    .await?;
    saved
        .map(|raw| serde_json::from_str(&raw).map_err(|error| sqlx::Error::Decode(Box::new(error))))
        .transpose()
}

#[cfg(test)]
pub(crate) async fn missions(
    db: &mut SqliteConnection,
    projects: &[(String, String)],
    target: Option<&str>,
) -> sqlx::Result<Value> {
    let allowed: Vec<_> = projects.iter().map(|(id, _)| id).collect();
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT a.mission_id,a.brief_json,coalesce(s.phase,'specify'),
           (SELECT json_group_array(project_id) FROM mission_members WHERE mission_id=a.mission_id)
         FROM mission_approvals a LEFT JOIN mission_delivery_gate g USING(mission_id)
         LEFT JOIN lifecycle_state s USING(build_id)
         WHERE (?1 IS NULL OR a.mission_id=?1)
           AND EXISTS(SELECT 1 FROM mission_members WHERE mission_id=a.mission_id)
           AND NOT EXISTS(SELECT 1 FROM mission_members m LEFT JOIN projects p USING(project_id)
             WHERE m.mission_id=a.mission_id AND (p.project_id IS NULL OR m.project_id NOT IN (SELECT value FROM json_each(?2))))
         ORDER BY a.sequence DESC LIMIT 32",
    )
    .bind(target)
    .bind(json!(allowed).to_string())
    .fetch_all(db)
    .await?;
    let mut found = Vec::new();
    for (mission_id, brief_json, phase, project_ids_json) in rows {
        let decode = |raw: &str| {
            serde_json::from_str::<Value>(raw).map_err(|error| sqlx::Error::Decode(Box::new(error)))
        };
        let brief = decode(&brief_json)?;
        let mut item = json!({
            "mission_id": mission_id,
            "phase": phase,
            "title": brief["title"],
            "project_ids": decode(&project_ids_json)?,
        });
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
        return Err(sqlx::Error::RowNotFound);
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
    async fn mutate(
        &self,
        tx: &mut SqliteConnection,
        name: &str,
        args: &Value,
    ) -> sqlx::Result<Value> {
        match name {
            "message_leader" => {
                let id = Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO toolkit_leader_turns
                     (turn_id,mission_id,build_id,round,source_operation,attempt_id,message,state)
                     VALUES(?,?,?,?,?,?,?,'queued')",
                )
                .bind(&id)
                .bind(self.mission)
                .bind(self.build)
                .bind(i64::from(self.round))
                .bind(self.op)
                .bind(self.attempt)
                .bind(args.to_string())
                .execute(tx)
                .await?;
                Ok(json!({"queued":true,"delivered":false,"turn_id":id}))
            }
            "complete_task" => {
                let n = sqlx::query(
                    "INSERT INTO toolkit_worker_reports VALUES(?,?,?)
                     ON CONFLICT(operation_id) DO NOTHING",
                )
                .bind(self.op)
                .bind(self.attempt)
                .bind(args.to_string())
                .execute(tx)
                .await?
                .rows_affected();
                Ok(if n == 1 {
                    json!({"recorded":true,"verificationRequired":true})
                } else {
                    json!({"error":"conflicting_report"})
                })
            }
            "update_todos" => {
                sqlx::query(
                    "INSERT INTO toolkit_worker_todos VALUES(?,?,?)
                     ON CONFLICT(attempt_id) DO UPDATE SET operation_id=excluded.operation_id,items=excluded.items",
                )
                .bind(self.attempt)
                .bind(self.op)
                .bind(args["todos"].to_string())
                .execute(tx)
                .await?;
                Ok(json!({"updated":true}))
            }
            _ => Err(sqlx::Error::Protocol("Invalid worker tool".into())),
        }
    }
}
