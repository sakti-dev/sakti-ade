use super::{Code, Error, INVALID, LARGE, Missions, Res, board, checks, store};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rusqlite::{Connection, params};
use sakti_protocol::{
    ApproveMissionProposal, CreateMissionProposal, MissionBoard, MissionProposals,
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
        s.read(move |c| store::proposal(c, &id)).await?,
    ))
}

async fn revise(State(s): State<Missions>, path: Key, request: Request) -> Res<Response> {
    let req: ReviseMissionProposal = body(request).await?;
    if req.expected_revision == 0 {
        return Err(INVALID);
    }
    Ok(json(StatusCode::OK, s.revise(key(path)?, req).await?))
}

async fn approve(State(s): State<Missions>, path: Key, request: Request) -> Res<Response> {
    let req: ApproveMissionProposal = body(request).await?;
    if req.revision == 0 {
        return Err(INVALID);
    }
    let (new, result) = s.approve(key(path)?, req).await?;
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
        s.read(move |c| store::mission(c, &id)).await?,
    ))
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

impl Page {
    fn keys(&self, c: &Connection, proposals: bool) -> Res<(Vec<String>, Option<String>)> {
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
                c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM mission_proposals WHERE sequence=?1 AND (?2 IS NULL OR origin_id=?2))",
                    params![after, self.origin_request_id], |r| r.get(0),
                )?
            } else {
                c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE sequence=?1)",
                    [after],
                    |r| r.get(0),
                )?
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
        let mut stmt = c.prepare(sql)?;
        let mut rows = stmt
            .query_map(params![after, limit + 1, args_origin], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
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
        .read(move |c| {
            let (keys, next_cursor) = page.keys(c, true)?;
            Ok(MissionProposals {
                proposals: keys
                    .into_iter()
                    .map(|id| store::proposal(c, &id))
                    .collect::<Res<_>>()?,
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
            .read(move |c| {
                let (keys, next_cursor) = page.keys(c, false)?;
                Ok(MissionBoard {
                    cards: keys
                        .iter()
                        .map(|id| board::card(c, id))
                        .collect::<Res<_>>()?,
                    next_cursor,
                })
            })
            .await?;
        return Ok(json(StatusCode::OK, result));
    }
    let result = s
        .read(move |c| {
            let (keys, next_cursor) = page.keys(c, false)?;
            Ok(MissionList {
                missions: keys
                    .into_iter()
                    .map(|id| store::mission(c, &id))
                    .collect::<Res<_>>()?,
                next_cursor,
            })
        })
        .await?;
    Ok(json(StatusCode::OK, result))
}
