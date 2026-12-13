//! Host-private ACP reverse requests. No native tool grants, MCP servers, or
//! model-supplied paths. A managed answer port is single-use and bound before
//! launch; the caller publishes its candidate only with a completed turn.
mod schema;

use super::Harnesses;
use crate::db;
use rusqlite::{OptionalExtension, params};
use sakti_protocol::{AgentSelection, Mission, PlanTurn, ProjectSnapshot, ProposalInput};
use sakti_runtime_contract::{RunPort, RunPurpose, RunRequest};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

const CREATE: &str = "create_mission";
const REQUEST: &str = "request_build_approval";
const LIST: &str = "_sakti/tools/list";
const CALL: &str = "_sakti/tools/call";

type PlanResult = Arc<OnceLock<Option<ProposalInput>>>;
type LeaderResult = Arc<OnceLock<u32>>;

pub(crate) async fn proposal(root: &Path, origin: &str) -> Result<Option<ProposalInput>, String> {
    let path = root.join("host.sqlite3");
    let origin = origin.to_owned();
    let body = tokio::task::spawn_blocking(move || {
        let db = db::open(path, db::Policy::Observation)?;
        db.query_row(
            "SELECT proposal FROM toolkit_plan_decisions JOIN plan_turns USING(request_id)
             WHERE request_id=? AND status='completed'",
            [origin],
            |row| row.get::<_, String>(0),
        )
        .optional()
    })
    .await
    .map_err(|_| "store_unavailable")?
    .map_err(|_| "store_unavailable")?;
    body.map(|s| serde_json::from_str(&s).map_err(|_| "invalid_request".to_owned()))
        .transpose()
}

pub(crate) fn plan(
    host: &Harnesses,
    turn: &PlanTurn,
    registry: ProjectSnapshot,
    validate: fn(&ProposalInput) -> bool,
) -> (RunPort, PlanResult) {
    let projects = registry
        .projects
        .into_iter()
        .filter(|p| {
            turn.project_scope.is_empty()
                || turn
                    .project_scope
                    .iter()
                    .any(|s| s.project_id == p.project_id)
        })
        .take(128)
        .map(|p| (p.project_id, p.name))
        .collect();
    let result = PlanResult::default();
    let role = Role::Plan {
        projects,
        exploration: turn.exploration_id.clone(),
        validate,
        result: result.clone(),
    };
    let port = bind(host, &turn.request_id, crate::plan::default_vibe(), role);
    (port, result)
}

pub(crate) fn leader(
    host: &Harnesses,
    mission: &Mission,
    request: &RunRequest,
    revision: u32,
) -> (RunPort, LeaderResult) {
    let result = LeaderResult::default();
    let role = Role::Leader {
        mission: mission.mission_id.clone(),
        revision,
        result: result.clone(),
    };
    let port = bind(host, &request.attempt_id, request.selection.clone(), role);
    (port, result)
}

fn bind(host: &Harnesses, operation: &str, selection: AgentSelection, role: Role) -> RunPort {
    host.scoped_port(Some(Arc::new(Grant {
        root: host.0.root.clone(),
        operation: operation.to_owned(),
        selection,
        role,
        claimed: AtomicBool::new(false),
    })))
}

enum Role {
    Plan {
        projects: Vec<(String, String)>,
        exploration: Option<String>,
        validate: fn(&ProposalInput) -> bool,
        result: PlanResult,
    },
    Leader {
        mission: String,
        revision: u32,
        result: LeaderResult,
    },
}

pub(super) struct Grant {
    root: PathBuf,
    operation: String,
    selection: AgentSelection,
    role: Role,
    claimed: AtomicBool,
}

impl Grant {
    pub(super) fn claim(&self, request: &RunRequest) -> bool {
        self.operation == request.attempt_id
            && self.root == request.data_dir
            && self.selection == request.selection
            && matches!(
                (&self.role, request.purpose),
                (Role::Plan { .. }, RunPurpose::Plan) | (Role::Leader { .. }, RunPurpose::Specify)
            )
            && !self.claimed.swap(true, Ordering::AcqRel)
    }

    // Early refusal for cancellation, edits and Build races. Publication checks
    // the same invariants again inside the origin's terminal write transaction.
    async fn active(self: &Arc<Self>) -> bool {
        let grant = self.clone();
        let read = tokio::task::spawn_blocking(move || {
            let db = db::open(grant.root.join("host.sqlite3"), db::Policy::Observation)?;
            match &grant.role {
                Role::Plan { .. } => db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM plan_turns
                     WHERE request_id=? AND status='running')",
                    [&grant.operation],
                    |row| row.get::<_, bool>(0),
                ),
                Role::Leader {
                    mission, revision, ..
                } => db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM specify_turns t
                     JOIN mission_delivery_gate g USING(mission_id)
                     WHERE t.mission_id=?1 AND turn_id=?2 AND revision_at_submit=?3
                     AND state='running' AND cancel_requested=0
                     AND spec_revision=?3 AND build_id IS NULL)",
                    params![mission, grant.operation, revision],
                    |row| row.get::<_, bool>(0),
                ),
            }
        });
        matches!(read.await, Ok(Ok(true)))
    }
}

#[derive(Deserialize)]
struct Request<T> {
    params: Call<T>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Call<T> {
    session_id: String,
    binding: String,
    name: String,
    arguments: T,
}

#[derive(Serialize, Deserialize)]
struct Review {
    revision: u32,
}

// Parse the original bytes, not just Value: duplicate structural fields must
// not become a second interpretation of a role, binding, or review target.
fn arguments<T: DeserializeOwned + Serialize>(wire: &[u8], params: &Value) -> Option<T> {
    let call = serde_json::from_slice::<Request<T>>(wire).ok()?.params;
    (serde_json::to_value(&call).ok()? == *params).then_some(call.arguments)
}

#[derive(PartialEq, Eq)]
enum Action {
    Proposal(Box<ProposalInput>),
    Review(u32),
}

pub(super) struct Session {
    grant: Arc<Grant>,
    session: String,
    token: String,
    accepted: Option<Action>,
    remaining: u8,
}

impl Session {
    pub(super) fn start(grant: &Arc<Grant>, session: &str, prompt: &mut Value) -> Self {
        // Providers may reuse session IDs across processes. Never reuse this
        // challenge or accept a role, Mission or origin from the peer.
        let token = uuid::Uuid::new_v4().to_string();
        prompt["_meta"]["saktiTools"] = json!({
            "version":1, "list":LIST, "call":CALL, "binding":token
        });
        Self {
            grant: grant.clone(),
            session: session.to_owned(),
            token,
            accepted: None,
            remaining: 32,
        }
    }

    pub(super) fn supports(method: &str) -> bool {
        matches!(method, LIST | CALL)
    }

    pub(super) async fn respond(
        &mut self,
        id: &Value,
        method: &str,
        p: &Value,
        wire: &[u8],
    ) -> Value {
        let denied = || {
            json!({
                "jsonrpc":"2.0","id":id,
                "error":{"code":-32602,"message":"Invalid or inactive Sakti tool request"}
            })
        };
        if self.remaining == 0 {
            return denied();
        }
        self.remaining -= 1;
        if p["sessionId"] != self.session
            || p["binding"] != self.token
            || p.as_object().map(|o| o.len()) != Some(if method == LIST { 2 } else { 4 })
        {
            return denied();
        }
        let value = if method == LIST {
            if !self.grant.active().await {
                return denied();
            }
            self.discovery()
        } else {
            let Some(action) = self.validate(wire, p) else {
                return denied();
            };
            if self.accepted.as_ref().is_some_and(|prev| prev != &action)
                || !self.grant.active().await
            {
                return denied();
            }
            self.accepted = Some(action);
            json!({"pendingTurnCompletion":true,"requiresHumanApproval":true})
        };
        json!({"jsonrpc":"2.0","id":id,"result":value})
    }

    fn discovery(&self) -> Value {
        match &self.grant.role {
            Role::Plan {
                projects,
                exploration,
                ..
            } => {
                let scope: Vec<_> = projects
                    .iter()
                    .map(|(id, name)| json!({"project_id":id,"name":name}))
                    .collect();
                json!({
                    "tools":[schema::create_mission()],"projects":scope,"exploration_id":exploration
                })
            }
            Role::Leader { revision, .. } => {
                json!({"tools":[schema::request_build_approval(*revision)]})
            }
        }
    }

    fn validate(&self, wire: &[u8], p: &Value) -> Option<Action> {
        match &self.grant.role {
            Role::Plan {
                projects,
                exploration,
                validate,
                ..
            } if p["name"] == CREATE => {
                let input = arguments::<ProposalInput>(wire, p)?;
                if !validate(&input)
                    || input
                        .projects
                        .iter()
                        .any(|p| !projects.iter().any(|(id, _)| id == &p.project_id))
                    || input
                        .brief
                        .exploration_ids
                        .iter()
                        .any(|id| Some(id) != exploration.as_ref())
                {
                    return None;
                }
                Some(Action::Proposal(Box::new(input)))
            }
            Role::Leader { revision, .. } if p["name"] == REQUEST => {
                let requested = arguments::<Review>(wire, p)?;
                (*revision != 0 && requested.revision == *revision)
                    .then_some(Action::Review(*revision))
            }
            _ => None,
        }
    }

    pub(super) fn finish(self) {
        match (&self.grant.role, self.accepted) {
            (Role::Plan { result, .. }, Some(Action::Proposal(input))) => {
                let _ = result.set(Some(*input));
            }
            (Role::Plan { result, .. }, None) => {
                // Do not dispatch another agent after a negotiated session
                // with no accepted action, including rejected requests.
                let _ = result.set(None);
            }
            (Role::Leader { result, .. }, Some(Action::Review(revision))) => {
                let _ = result.set(revision);
            }
            _ => {}
        }
    }
}
