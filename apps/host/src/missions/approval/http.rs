use super::{Code, Error, INVALID, LARGE, Missions, Res, board, checks, store};
use crate::lifecycle_contract::PermissionMode;
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{
    ApproveMissionProposal, CreateMissionProposal, MissionBoard, MissionDetail, MissionProposals,
    Missions as MissionList, RetryMissionLeader, ReviseMissionProposal,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

pub(crate) fn router(service: Missions) -> Router {
    Router::new()
        .route(
            "/v1/mission-proposals",
            get(proposals).post(create).fallback(method),
        )
        .route(
            "/v1/mission-proposals/{id}",
            get(proposal).put(revise).fallback(method),
        )
        .route(
            "/v1/mission-proposals/{id}/approval",
            post(approve).fallback(method),
        )
        .route("/v1/missions", get(missions).fallback(method))
        .route("/v1/missions/{id}", get(mission).fallback(method))
        .route(
            "/v1/missions/{id}/explore-reports",
            post(attach_explore_report).fallback(method),
        )
        .route(
            "/v1/missions/{id}/permission-mode",
            put(set_permission_mode).fallback(method),
        )
        .route(
            "/v1/missions/{id}/leader-retries",
            post(retry).fallback(method),
        )
        .with_state(service)
}

fn json<T: Serialize>(status: StatusCode, value: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

async fn method() -> Response {
    json(
        StatusCode::METHOD_NOT_ALLOWED,
        serde_json::json!({
                    "code": "invalid_request"
        }),
    )
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        if let Self::Conflict(p) = self {
            return json(StatusCode::CONFLICT, p);
        }
        let code = self.code();
        let status = match code {
            "invalid_request" => StatusCode::BAD_REQUEST,
            "proposal_not_found" | "mission_not_found" | "origin_turn_not_found" => {
                StatusCode::NOT_FOUND
            }
            "leader_attempt_conflict" | "request_id_conflict" | "revision_exhausted" => {
                StatusCode::CONFLICT
            }
            "request_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
            "store_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        json(status, serde_json::json!({"code": code}))
    }
}

async fn body<T: DeserializeOwned + Serialize>(request: Request) -> Res<T> {
    const LIMIT: usize = 64 * 1024;
    let (parts, body) = request.into_parts();
    if parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|n| n > LIMIT as u64)
    {
        return Err(LARGE);
    }
    let bytes = to_bytes(body, LIMIT).await.map_err(|e| {
        if std::error::Error::source(&e).is_some_and(|s| s.is::<http_body_util::LengthLimitError>())
        {
            LARGE
        } else {
            INVALID
        }
    })?;
    if !parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok()?.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(INVALID);
    }
    let decoded: T = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    // Protocol types intentionally share permissive serde derives. Do not silently accept caller-
    // supplied commits, approval state, paths, or missing nullable fields in a write operation.
    let supplied: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if serde_json::to_value(&decoded).map_err(|_| INVALID)? != supplied {
        return Err(INVALID);
    }
    Ok(decoded)
}
type Key = Result<Path<String>, axum::extract::rejection::PathRejection>;

fn key(path: Key) -> Res<String> {
    let Path(id) = path.map_err(|_| INVALID)?;
    checks::id(&id)?;
    Ok(id)
}

async fn create(State(s): State<Missions>, request: Request) -> Res<Response> {
    let (new, p) = s
        .create(body::<CreateMissionProposal>(request).await?)
        .await?;
    Ok(json(
        if new {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        p,
    ))
}

async fn proposal(State(s): State<Missions>, path: Key) -> Res<Response> {
    let id = key(path)?;
    Ok(json(
        StatusCode::OK,
        s.read(async move |c| store::proposal(c, &id).await).await?,
    ))
}

async fn revise(State(s): State<Missions>, path: Key, request: Request) -> Res<Response> {
    let req: ReviseMissionProposal = body(request).await?;
    if req.expected_revision == 0 {
        return Err(INVALID);
    }
    Ok(json(StatusCode::OK, s.revise(key(path)?, req).await?))
}

#[derive(Deserialize, Serialize)]
struct ApproveWithPermission {
    #[serde(flatten)]
    approval: ApproveMissionProposal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    permission_mode: Option<PermissionMode>,
}

async fn approve(State(s): State<Missions>, path: Key, request: Request) -> Res<Response> {
    let ApproveWithPermission {
        approval: req,
        permission_mode,
    } = body(request).await?;
    if req.revision == 0 {
        return Err(INVALID);
    }
    let (new, result) = s.approve(key(path)?, req, permission_mode).await?;
    Ok(json(
        if new {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        result,
    ))
}

async fn mission(State(s): State<Missions>, path: Key) -> Res<Response> {
    let id = key(path)?;
    Ok(json(
        StatusCode::OK,
        s.read(async move |c| {
            let detail = mission_detail(c, &id).await?;
            let mut value = serde_json::to_value(&detail).map_err(|_| super::STORE)?;
            if matches!(detail, MissionDetail::Delivery(_)) {
                let build_mode: Option<String> = sqlx::query_scalar(
                    "SELECT w.mode FROM mission_delivery_gate g JOIN worker_modes w USING(build_id) WHERE g.mission_id=?",
                ).bind(&id).fetch_optional(&mut *c).await?;
                let mode = match build_mode {
                    Some(mode) => Some(mode),
                    None => crate::db::mission_permissions::effective_mode_sqlx(c, &id).await?,
                };
                if let Some(mode) = mode {
                    value["permission_mode"] = mode.into();
                }
            }
            Ok(value)
        }).await?,
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PermissionPick {
    permission_mode: PermissionMode,
}

async fn set_permission_mode(
    State(s): State<Missions>,
    path: Key,
    request: Request,
) -> Res<Response> {
    let id = key(path)?;
    let pick: PermissionPick = body(request).await?;
    let mode = store::label(&pick.permission_mode)?;
    let mission = id.clone();
    let change_permission = s.ports.change_permission.clone();
    tokio::spawn(async move {
        let update = async move {
            s.write(move |db| {
                Box::pin(async move {
                    store::mission(db, &mission).await?;
                    sqlx::query(
                        "INSERT INTO mission_permission_overrides (mission_id,mode) VALUES (?,?)
                 ON CONFLICT(mission_id) DO UPDATE SET mode=excluded.mode",
                    )
                    .bind(&mission)
                    .bind(&mode)
                    .execute(&mut *db)
                    .await?;
                    sqlx::query(
                        "INSERT INTO worker_modes (build_id,mode)
                 SELECT build_id,?2 FROM mission_delivery_gate JOIN lifecycle_state USING(build_id)
                 WHERE mission_id=?1
                 ON CONFLICT(build_id) DO UPDATE SET mode=excluded.mode",
                    )
                    .bind(&mission)
                    .bind(mode)
                    .execute(db)
                    .await?;
                    Ok(())
                })
            })
            .await
        };
        change_permission(id, pick.permission_mode, Box::pin(update)).await?;
        Ok(json(StatusCode::OK, pick))
    })
    .await
    .map_err(|_| super::STORE)?
}

async fn mission_detail(c: &mut SqliteConnection, id: &str) -> Res<MissionDetail> {
    if let Some(mission) = board::detail(c, id).await? {
        return Ok(MissionDetail::Onboarding(mission));
    }
    Ok(MissionDetail::Delivery(Box::new(
        store::mission(c, id).await?,
    )))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExploreReportPick {
    worker_id: String,
}

async fn attach_explore_report(
    State(s): State<Missions>,
    path: Key,
    request: Request,
) -> Res<Response> {
    let id = key(path)?;
    let pick: ExploreReportPick = body(request).await?;
    checks::id(&pick.worker_id)?;
    let attachment = s
        .write(move |db| {
            Box::pin(async move {
                let mission = store::mission(db, &id).await?;
                let pinned: Option<String> = sqlx::query_scalar(
            "SELECT attempt_id FROM mission_explore_reports WHERE mission_id=? AND worker_id=?",
        ).bind(&id).bind(&pick.worker_id).fetch_optional(&mut *db).await?;
                let attempt = if let Some(pinned) = pinned {
                    pinned
                } else {
                    let count: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM mission_explore_reports WHERE mission_id=?",
                    )
                    .bind(&id)
                    .fetch_one(&mut *db)
                    .await?;
                    if count >= 8 {
                        return Err(Code("explore_report_limit"));
                    }
                    let projects = mission
                        .projects
                        .iter()
                        .map(|p| p.project_id.as_str())
                        .collect::<Vec<_>>();
                    let attempt = crate::db::explore_reports::completed_attempt(
                        db,
                        &pick.worker_id,
                        &projects,
                    )
                    .await?
                    .ok_or(Code("explore_report_unavailable"))?;
                    sqlx::query("INSERT INTO mission_explore_reports VALUES (?,?,?)")
                        .bind(&id)
                        .bind(&pick.worker_id)
                        .bind(&attempt)
                        .execute(db)
                        .await?;
                    attempt
                };
                Ok(serde_json::json!({"worker_id":pick.worker_id,"attempt_id":attempt}))
            })
        })
        .await?;
    Ok(json(StatusCode::OK, attachment))
}

async fn retry(State(s): State<Missions>, path: Key, request: Request) -> Res<Response> {
    let (new, m) = s
        .retry(key(path)?, body::<RetryMissionLeader>(request).await?)
        .await?;
    Ok(json(
        if new {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        },
        m,
    ))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    origin_request_id: Option<String>,
    limit: Option<u32>,
    after: Option<String>,
    view: Option<MissionView>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MissionView {
    Board,
}
type Paging = Result<Query<Page>, axum::extract::rejection::QueryRejection>;
type MissionKeys = (Vec<(String, bool)>, Option<String>);

impl Page {
    async fn mission_keys(&self, c: &mut SqliteConnection) -> Res<MissionKeys> {
        if !board::installed(c).await? {
            let (keys, cursor) = self.keys(c, false).await?;
            return Ok((keys.into_iter().map(|id| (id, false)).collect(), cursor));
        }
        let limit = self.limit.unwrap_or(50);
        if !(1..=100).contains(&limit) || self.origin_request_id.is_some() {
            return Err(INVALID);
        }
        // Separate cursor partitions preserve existing delivery cursors.
        let (kind, after) = match self.after.as_deref() {
            None => (0, 0),
            Some(cursor) => {
                let (prefix, tail) = cursor.split_once(':').ok_or(INVALID)?;
                let (kind, cursor_exists) = match prefix {
                    "m" => (
                        0,
                        "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE sequence=?)",
                    ),
                    "o" => (
                        1,
                        "SELECT EXISTS(SELECT 1 FROM onboarding_missions WHERE sequence=?)",
                    ),
                    _ => return Err(INVALID),
                };
                let seq = tail.parse::<i64>().map_err(|_| INVALID)?;
                if seq <= 0 || seq.to_string() != tail {
                    return Err(INVALID);
                }
                if !sqlx::query_scalar::<_, bool>(cursor_exists)
                    .bind(seq)
                    .fetch_one(&mut *c)
                    .await?
                {
                    return Err(INVALID);
                }
                (kind, seq)
            }
        };
        let mut rows: Vec<(bool, i64, String)> = sqlx::query_as(
            "SELECT kind,sequence,mission_id FROM (
               SELECT 0 AS kind,sequence,mission_id FROM mission_approvals
               UNION ALL SELECT 1,sequence,mission_id FROM onboarding_missions
             ) WHERE (kind,sequence)>(?1,?2) ORDER BY kind,sequence LIMIT ?3",
        )
        .bind(kind)
        .bind(after)
        .bind(limit + 1)
        .fetch_all(c)
        .await?;
        let cursor = if rows.len() > limit as usize {
            rows.pop();
            rows.last().map(|(onboarding, seq, _)| {
                format!("{}:{seq}", if *onboarding { "o" } else { "m" })
            })
        } else {
            None
        };
        Ok((
            rows.into_iter().map(|(kind, _, id)| (id, kind)).collect(),
            cursor,
        ))
    }

    async fn keys(
        &self,
        c: &mut SqliteConnection,
        proposals: bool,
    ) -> Res<(Vec<String>, Option<String>)> {
        let limit = self.limit.unwrap_or(50);
        if !(1..=100).contains(&limit) {
            return Err(INVALID);
        }
        let prefix = if proposals {
            if self.view.is_some() {
                return Err(INVALID);
            }
            if let Some(id) = &self.origin_request_id {
                checks::id(id)?;
            }
            format!("p:{}:", self.origin_request_id.as_deref().unwrap_or("all"))
        } else {
            if self.origin_request_id.is_some() {
                return Err(INVALID);
            }
            "m:".to_owned()
        };
        let after = match &self.after {
            None => 0,
            Some(cursor) => {
                let tail = cursor.strip_prefix(&prefix).ok_or(INVALID)?;
                let n = tail.parse::<i64>().map_err(|_| INVALID)?;
                if n <= 0 || n.to_string() != tail {
                    return Err(INVALID);
                }
                n
            }
        };
        if after != 0 {
            let valid: bool = if proposals {
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mission_proposals WHERE sequence=?1 AND (?2 IS NULL OR origin_id=?2))",
                ).bind(after).bind(&self.origin_request_id).fetch_one(&mut *c).await?
            } else {
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE sequence=?1)",
                )
                .bind(after)
                .fetch_one(&mut *c)
                .await?
            };
            if !valid {
                return Err(INVALID);
            }
        }
        let (sql, args_origin) = if proposals {
            (
                "SELECT sequence,proposal_id FROM mission_proposals WHERE sequence>?1 AND (?3 IS NULL OR origin_id=?3) ORDER BY sequence LIMIT ?2",
                self.origin_request_id.as_deref(),
            )
        } else {
            (
                "SELECT sequence,mission_id FROM mission_approvals WHERE sequence>?1 AND ?3 IS NULL ORDER BY sequence LIMIT ?2",
                None,
            )
        };
        let mut rows: Vec<(i64, String)> = sqlx::query_as(sql)
            .bind(after)
            .bind(limit + 1)
            .bind(args_origin)
            .fetch_all(c)
            .await?;
        let cursor = if rows.len() > limit as usize {
            rows.pop();
            rows.last().map(|(seq, _)| format!("{prefix}{seq}"))
        } else {
            None
        };
        Ok((rows.into_iter().map(|(_, id)| id).collect(), cursor))
    }
}

async fn proposals(State(s): State<Missions>, q: Paging) -> Res<Response> {
    let Query(page) = q.map_err(|_| Code("invalid_request"))?;
    let result = s
        .read(async move |c| {
            let (keys, next_cursor) = page.keys(c, true).await?;
            let mut proposals = Vec::with_capacity(keys.len());
            for id in keys {
                proposals.push(store::proposal(c, &id).await?);
            }
            Ok(MissionProposals {
                proposals,
                next_cursor,
            })
        })
        .await?;
    Ok(json(StatusCode::OK, result))
}

async fn missions(State(s): State<Missions>, q: Paging) -> Res<Response> {
    let Query(page) = q.map_err(|_| INVALID)?;
    if let Some(MissionView::Board) = page.view {
        let result = s
            .read(async move |c| {
                let (keys, next_cursor) = page.mission_keys(c).await?;
                let mut cards = Vec::with_capacity(keys.len());
                for (id, setup) in keys {
                    cards.push(if setup {
                        board::onboarding_card(c, &id).await?
                    } else {
                        board::card(c, &id).await?
                    });
                }
                Ok(MissionBoard { cards, next_cursor })
            })
            .await?;
        return Ok(json(StatusCode::OK, result));
    }
    let result = s
        .read(async move |c| {
            let (keys, next_cursor) = page.mission_keys(c).await?;
            let mut missions = Vec::with_capacity(keys.len());
            for (id, _) in keys {
                missions.push(mission_detail(c, &id).await?);
            }
            Ok(MissionList {
                missions,
                next_cursor,
            })
        })
        .await?;
    Ok(json(StatusCode::OK, result))
}
