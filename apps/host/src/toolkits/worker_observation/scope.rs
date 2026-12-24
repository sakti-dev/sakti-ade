//! Authority for Worker observation: who may see which Worker.
//!
//! Both supported roles already hold an exact durable grant elsewhere in the
//! Host. This module never accepts a Mission, Build or Project from the caller's
//! arguments; it re-proves the same durable turn and then derives visibility
//! from tables the role itself owns.
//!
//! * Captain (`Scope::Plan`) — the plan turn is live, its subagents are the
//!   children recorded under the Captain conversation, and a Mission is visible
//!   only when every member Project is registered and inside the caller's
//!   explicit Project scope (the same check `captain_missions_sqlx` applies).
//!   An empty explicit scope therefore sees only the Captain's own children.
//! * Build Leader (`Scope::Specify`) — the specify turn is live for exactly one
//!   Mission, so only that Mission's Workers and that turn's own children are
//!   visible.
//!
//! Anything else fails closed: an unsupported scope sees nothing at all.
use super::CAPTAIN_CONVERSATION;
use crate::db::activity::Scope;
use reylo::sqlx::{self, SqliteConnection};

/// Missions beyond this bound are not listed. The caller sees the newest.
const MAX_MISSIONS: i64 = 32;
const MAX_PROJECTS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Captain,
    Leader,
}

impl Kind {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Captain => "captain",
            Self::Leader => "leader",
        }
    }

    /// The `subagent_runs.parent_scope` this role's children record.
    pub(super) fn parent_scope(self) -> &'static str {
        match self {
            Self::Captain => "plan",
            Self::Leader => "specify",
        }
    }
}

pub(super) struct Viewer {
    pub(super) kind: Kind,
    /// The turn whose own children are always visible.
    pub(super) parent: String,
    /// The conversation binding that keeps earlier children visible.
    pub(super) conversation: Option<String>,
    /// Authorized Missions in deterministic order. Empty for a Captain whose
    /// explicit Project scope is empty or unverifiable.
    pub(super) missions: Vec<String>,
}

impl Viewer {
    pub(super) fn all(&self) -> bool {
        !self.missions.is_empty()
    }

    /// The one Mission a live Build Leader turn owns, whose explicitly linked
    /// Explore records it may observe across the Captain boundary.
    ///
    /// A Captain gets `None` here on purpose: its own child journal already
    /// covers what it launched, so a Mission link never widens its view.
    pub(super) fn mission(&self) -> Option<&str> {
        match self.kind {
            Kind::Leader => self.missions.first().map(String::as_str),
            Kind::Captain => None,
        }
    }
}

/// `Ok(None)` is a closed door: unsupported scope, a revoked parent turn, or a
/// Mission binding that cannot be proven. Callers report one indistinguishable
/// denial so a leaked identifier reveals nothing.
pub(super) async fn resolve(
    db: &mut SqliteConnection,
    scope: Scope,
    parent_turn: &str,
    mission: Option<&str>,
    projects: &[String],
) -> sqlx::Result<Option<Viewer>> {
    if parent_turn.is_empty() || parent_turn.len() > 64 || parent_turn.contains('\0') {
        return Ok(None);
    }
    match scope {
        Scope::Plan => captain(db, parent_turn, projects).await,
        Scope::Specify => leader(db, parent_turn, mission).await,
        _ => Ok(None),
    }
}

async fn captain(
    db: &mut SqliteConnection,
    parent_turn: &str,
    projects: &[String],
) -> sqlx::Result<Option<Viewer>> {
    let installed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='captain_attempts' AND type='table')",
    )
    .fetch_one(&mut *db)
    .await?;
    // Mirrors the Captain turn fence: either the logical plan turn or its current
    // physical attempt is the same live authority. Selection equality and the
    // registry revision stay the Code Mode dispatcher's own proof.
    let live: bool = if installed {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM captain_attempts a JOIN plan_turns t
                ON t.request_id=a.logical_id WHERE a.attempt_id=?1 AND t.status='running')
             OR EXISTS(SELECT 1 FROM plan_turns WHERE request_id=?1 AND status='running')",
        )
        .bind(parent_turn)
        .fetch_one(&mut *db)
        .await?
    } else {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM plan_turns WHERE request_id=? AND status='running')",
        )
        .bind(parent_turn)
        .fetch_one(&mut *db)
        .await?
    };
    if !live {
        return Ok(None);
    }
    if projects.len() > MAX_PROJECTS {
        return Ok(None);
    }
    let allowed: Vec<&str> = projects
        .iter()
        .map(String::as_str)
        .filter(|id| crate::work_slices::store::uuid(id).as_deref() == Some(*id))
        .collect();
    // Fail closed: an explicit scope we cannot fully parse authorizes no Mission.
    if allowed.len() != projects.len() {
        return Ok(None);
    }
    let missions = if allowed.is_empty() {
        vec![]
    } else {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT a.mission_id FROM mission_approvals a
             WHERE EXISTS(SELECT 1 FROM mission_members WHERE mission_id=a.mission_id)
               AND NOT EXISTS(SELECT 1 FROM mission_members m LEFT JOIN projects p USING(project_id)
                 WHERE m.mission_id=a.mission_id AND (p.project_id IS NULL
                   OR m.project_id NOT IN (SELECT value FROM json_each(?1))))
             ORDER BY a.sequence DESC LIMIT ?2",
        )
        .bind(serde_json::json!(allowed).to_string())
        .bind(MAX_MISSIONS)
        .fetch_all(&mut *db)
        .await?;
        rows
    };
    Ok(Some(Viewer {
        kind: Kind::Captain,
        parent: parent_turn.to_owned(),
        conversation: Some(CAPTAIN_CONVERSATION.to_owned()),
        missions,
    }))
}

async fn leader(
    db: &mut SqliteConnection,
    parent_turn: &str,
    mission: Option<&str>,
) -> sqlx::Result<Option<Viewer>> {
    let Some(mission) = mission else {
        return Ok(None);
    };
    if crate::work_slices::store::uuid(mission).as_deref() != Some(mission) {
        return Ok(None);
    }
    let conversation: Option<String> = sqlx::query_scalar(
        "SELECT a.conversation_id FROM specify_turns t JOIN mission_approvals a USING(mission_id)
         WHERE t.turn_id=?1 AND t.mission_id=?2 AND t.state='running' AND t.cancel_requested=0",
    )
    .bind(parent_turn)
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?;
    let Some(conversation) = conversation else {
        return Ok(None);
    };
    Ok(Some(Viewer {
        kind: Kind::Leader,
        parent: parent_turn.to_owned(),
        conversation: Some(conversation),
        missions: vec![mission.to_owned()],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_keys_match_the_child_journal() {
        assert_eq!(Kind::Captain.parent_scope(), "plan");
        assert_eq!(Kind::Leader.parent_scope(), "specify");
        assert_ne!(Kind::Captain.key(), Kind::Leader.key());
        // The stable cursor binding must not depend on the volatile turn ID.
        let a = super::super::cursor::Binding::new(Kind::Captain.key(), Some(CAPTAIN_CONVERSATION));
        let b = super::super::cursor::Binding::new(Kind::Captain.key(), Some(CAPTAIN_CONVERSATION));
        assert_eq!(
            super::super::cursor::resume_read(
                &a,
                &super::super::cursor::read(&b, "w", "a", 0, &super::super::cursor::digest("x"))
            )
            .map(|cursor| cursor.worker),
            Some("w".to_owned())
        );
    }
}
