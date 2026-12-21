//! Read-only evidence for the Context inspector. Existing chat endpoints own
//! session navigation and transcript order. An operation is one runtime turn.
use std::path::PathBuf;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::db::{self, Policy};

pub(crate) fn router(root: PathBuf) -> Router {
    Router::new()
        .route("/v1/conversation-context/{operation}", get(context))
        .route("/v1/conversation-context/{operation}/raw", get(raw_context))
        .route(
            "/v1/conversation-context/workers/{attempt}",
            get(worker_operations),
        )
        .with_state(root)
}

#[derive(Default, Deserialize)]
struct Page {
    after_tool: Option<i64>,
}

type ContextError = (StatusCode, Json<Value>);

fn error(status: StatusCode, code: &'static str) -> ContextError {
    (status, Json(json!({"code": code})))
}

async fn context(
    State(root): State<PathBuf>,
    Path(operation): Path<String>,
    Query(page): Query<Page>,
) -> Result<Response, ContextError> {
    let operation = Uuid::parse_str(&operation)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "invalid_operation_id"))?
        .to_string();
    if page.after_tool.is_some_and(|after| after < 0) {
        return Err(error(StatusCode::BAD_REQUEST, "invalid_tool_cursor"));
    }
    let value = tokio::task::spawn_blocking(move || {
        let mut db = db::open(root.join("host.sqlite3"), Policy::Observation)?;
        let tx = db.transaction()?;
        let value = read(&tx, &operation, page.after_tool.unwrap_or_default())?;
        tx.commit()?;
        Ok::<_, rusqlite::Error>(value)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "context_unavailable"))?
    .ok_or_else(|| error(StatusCode::NOT_FOUND, "unknown_operation"))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCursor {
    after: Option<u64>,
}

// Check immutable operation identities/selections only; never materialize conversation text
// or scan native session files to manufacture an apparent historical capture.
const RAW_KNOWN: &str = r#"
SELECT json_extract(selection,'$.agent_id') FROM conversation_context_inputs WHERE operation_id=?1
UNION ALL SELECT json_extract(coalesce(m.selection,k.selection_json),'$.configuration.agent_id')
 FROM worker_runs w LEFT JOIN worker_operation_models m USING(operation_id) LEFT JOIN worker_control k ON k.attempt_id=w.attempt_id WHERE w.operation_id=?1
UNION ALL SELECT json_extract(selection,'$.configuration.agent_id') FROM specify_turns WHERE turn_id=?1
UNION ALL SELECT json_extract(a.selection_json,'$.configuration.agent_id') FROM mission_attempts m
 JOIN mission_approvals a USING(mission_id) WHERE m.attempt_id=?1
UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM plan_turns p
 LEFT JOIN plan_answer_selections s USING(request_id) WHERE p.request_id=?1
UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM captain_attempts c
 LEFT JOIN plan_answer_selections s ON s.request_id=c.logical_id WHERE c.attempt_id=?1
UNION ALL SELECT coalesce(json_extract(n.selection,'$.configuration.agent_id'),json_extract(m.selection_json,'$.configuration.agent_id'))
 FROM verify_runs v LEFT JOIN verify_native_attempts n USING(run_id) LEFT JOIN verify_chat_attempts a USING(run_id)
 LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=?1
UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM subagent_attempts a
 JOIN subagent_assignments s USING(child_id) WHERE a.attempt_id=?1
UNION ALL SELECT json_extract(s.selection,'$.configuration.agent_id') FROM assessment_attempts a
 JOIN assessment_sessions s ON s.id=a.session WHERE a.id=?1
UNION ALL SELECT json_extract(h.value,'$.selection.configuration.agent_id') FROM project_onboarding o,
 json_each(o.document,'$.history') h WHERE json_extract(h.value,'$.turn_id')=?1 OR EXISTS(
 SELECT 1 FROM json_each(h.value,'$.continuation_ids') ids WHERE ids.value=?1)
UNION ALL SELECT NULL FROM project_onboarding WHERE json_extract(document,'$.attempt')=?1
LIMIT 1"#;

async fn raw_context(
    State(root): State<PathBuf>,
    Path(op): Path<String>,
    page: Result<Query<RawCursor>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let respond = |status: StatusCode, body: Value| {
        (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
    };
    let Ok(id) = Uuid::parse_str(&op) else {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"code":"invalid_operation_id"}),
        );
    };
    let Ok(Query(cursor)) = page else {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"code":"invalid_raw_cursor"}),
        );
    };
    let after = cursor.after.unwrap_or_default();
    if after > 9_007_199_254_740_991 {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"code":"invalid_raw_cursor"}),
        );
    }
    let op = id.to_string();
    let result=tokio::task::spawn_blocking(move||{
        let mut c=db::open(root.join("host.sqlite3"),Policy::Observation)?;
        let tx=c.transaction()?;
        let result=if let Some(page)=db::conversation_context::raw::page(&tx,&op,after)?{ Some(page) }
        else{
            let runtime:Option<Option<String>>=tx.query_row(RAW_KNOWN,[&op],|r|r.get(0)).optional()?;
            runtime.map(|name|{
                let rt=name.as_deref().filter(|v|matches!(*v,"pi"|"codex"|"mistral-vibe"));
                let status=if name.is_some() && rt.is_none(){"unsupported"}else{"not_recorded"};
                json!({"operation_id":op,"runtime":rt,"capture_status":status,"events":[],"next_after":null})
            })
        };
        tx.commit()?; Ok::<_,rusqlite::Error>(result)
    }).await;
    match result {
        Ok(Ok(Some(value))) => respond(StatusCode::OK, value),
        Ok(Ok(None)) => respond(StatusCode::NOT_FOUND, json!({"code":"unknown_operation"})),
        _ => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code":"context_unavailable"}),
        ),
    }
}

#[derive(Deserialize)]
struct WorkerPage {
    #[serde(default)]
    after_generation: u32,
}

async fn worker_operations(
    State(root): State<PathBuf>,
    Path(attempt): Path<String>,
    Query(page): Query<WorkerPage>,
) -> Result<Response, ContextError> {
    let attempt = Uuid::parse_str(&attempt)
        .map_err(|_| error(StatusCode::BAD_REQUEST, "invalid_attempt_id"))?
        .to_string();
    let value = tokio::task::spawn_blocking(move || {
        let db = db::open(root.join("host.sqlite3"), Policy::Observation)?;
        read_worker_operations(&db, &attempt, page.after_generation)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "context_unavailable"))?
    .ok_or_else(|| error(StatusCode::NOT_FOUND, "unknown_attempt"))?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}

fn read_worker_operations(
    db: &Connection,
    attempt: &str,
    after: u32,
) -> rusqlite::Result<Option<Value>> {
    let exists = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts WHERE attempt_id=?1)",
        [attempt],
        |row| row.get::<_, bool>(0),
    )?;
    if !exists {
        return Ok(None);
    }
    const LIMIT: usize = 64;
    let mut query = db.prepare(
        "SELECT operation_id,generation FROM worker_runs
         WHERE attempt_id=?1 AND generation>?2 ORDER BY generation LIMIT ?3",
    )?;
    let mut operations = query
        .query_map(params![attempt, after, LIMIT + 1], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if operations.len() > LIMIT {
        operations.pop();
        operations.last().map(|(_, generation)| *generation)
    } else {
        None
    };
    let operations: Vec<_> = operations
        .into_iter()
        .map(|(operation, generation)| json!({"operation_id":operation,"generation":generation}))
        .collect();
    Ok(Some(
        json!({"operations":operations,"next_after_generation":next}),
    ))
}

const TRANSCRIPT: &str = "
SELECT json_object('role','captain','user',user_text,'assistant',assistant_text,'state',status,'error',error_code)
  FROM plan_turns WHERE request_id=?1
UNION ALL
SELECT json_object('role','leader','user',prompt,'assistant',reply,'state',state,'error',error)
  FROM specify_turns WHERE turn_id=?1
UNION ALL
SELECT json_object('role','leader','assistant',reply,'state',state,'error',error_code)
  FROM mission_attempts WHERE attempt_id=?1
UNION ALL
SELECT json_object('role','worker','attempt_id',w.attempt_id,'user',m.text,'assistant',w.output,
                   'state',m.status,'dispatch',w.dispatch,'reaped',json(iif(w.reaped=1,'true','false')),'error',w.error_code)
  FROM worker_runs w LEFT JOIN worker_chat_messages m ON m.operation_id=w.operation_id
  WHERE w.operation_id=?1
UNION ALL
SELECT json_object('role','verify','user',m.text,'assistant',v.partial_text,
                   'state',v.state,'dispatch',v.dispatch,'error',v.error_code)
  FROM verify_runs v LEFT JOIN verify_chat_attempts a ON a.run_id=v.run_id
  LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=?1
LIMIT 1";

const TOOL_PAGE: usize = 16;

fn read(db: &Connection, operation: &str, after: i64) -> rusqlite::Result<Option<Value>> {
    let transcript: Option<String> = db
        .query_row(TRANSCRIPT, [operation], |row| row.get(0))
        .optional()?;
    let input: Option<String> = db
        .query_row(
            "SELECT json_object('purpose',purpose,'captured_ms',captured_ms,'selection',json(selection),
                                'effective_model',effective_model,'host_instructions',instructions,'adapter_input',json(input),'usage',json(usage),
                                'instruction_delivery',d.instruction_delivery,'instruction_refresh_reason',d.instruction_refresh_reason,
                                'session_transition',d.session_transition)
             FROM conversation_context_inputs i LEFT JOIN conversation_context_delivery d ON d.input_ordinal=i.ordinal
             WHERE i.operation_id=?1 ORDER BY i.ordinal DESC LIMIT 1",
            [operation],
            |row| row.get(0),
        )
        .optional()?;
    if transcript.is_none() && input.is_none() {
        return Ok(None);
    }

    let mut query = db.prepare(
        "SELECT t.ordinal,json_object('id',t.ordinal,'name',t.tool,'started_ms',t.started_ms,
                                     'ended_ms',t.ended_ms,'status',t.status,
                                     'arguments',json(t.arguments),'result',json(t.result))
         FROM conversation_context_inputs i JOIN conversation_context_tools t ON t.input_ordinal=i.ordinal
         WHERE i.operation_id=?1 AND t.ordinal>?2 ORDER BY t.ordinal LIMIT ?3",
    )?;
    let mut tools = query
        .query_map(params![operation, after, TOOL_PAGE + 1], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if tools.len() > TOOL_PAGE {
        tools.pop();
        tools.last().map(|(id, _)| *id)
    } else {
        None
    };
    let tools = tools
        .into_iter()
        .map(|(_, raw)| decode(&raw))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let worker_activity: Option<String> = db.query_row(
        "SELECT json_object('started_ms',r.started_ms,'ended_ms',r.ended_ms,'tools',json((
             SELECT json_group_array(json_object('id',ordinal,'kind',kind,'path',path,'status',status) ORDER BY ordinal)
             FROM worker_activity_tools WHERE operation_id=r.operation_id
         ))) FROM worker_activity_runs r WHERE r.operation_id=?1",
        [operation], |row| row.get(0),
    ).optional()?;
    Ok(Some(json!({
        "operation_id": operation,
        "transcript": transcript.as_deref().map(decode).transpose()?,
        "prepared_input": input.as_deref().map(decode).transpose()?,
        "sakti_tool_calls": tools,
        "next_after_tool": next,
        "worker_activity": worker_activity.as_deref().map(decode).transpose()?,
    })))
}

fn decode(raw: &str) -> rusqlite::Result<Value> {
    serde_json::from_str(raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}
