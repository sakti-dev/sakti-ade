//! A role-owned journal, separate from the adjudicated verdict. Nothing here
//! can publish a verdict or infer that a failed prompt was not offered.
use super::{DB, Res, STALE, Service, check, review, store::Snapshot};
use crate::{
    builds::reference_delivery,
    plan::{
        continuity,
        native::{
            Checkpoint, ContinuityState, InstructionDelivery, NativePlan, PiPreOffer,
            SessionPosition,
        },
    },
};
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::AgentSelection;
use sakti_runtime_contract::{DispatchState, RunCompletion, RunErrorCode, RunFailure, RunRequest};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(super) fn supported(s: &AgentSelection) -> bool {
    matches!(
        s.configuration.agent_id.as_str(),
        "pi" | "codex" | "mistral-vibe"
    )
}

pub(super) fn hash(s: &[u8]) -> String {
    format!("{:x}", Sha256::digest(s))
}

pub(super) fn context(
    request: &review::ReviewRequest,
    prior: Option<&crate::lifecycle_contract::ReviewVerdict>,
) -> Res<String> {
    let mut v = serde_json::to_value(request)?;
    let map = v.as_object_mut().ok_or(DB)?;
    map.remove("run_id"); // A physical attempt is not evidence.
    if let Some(p) = prior {
        map.insert("prior_verdict".into(), json!(p));
    }
    let raw = serde_json::to_string(&v)?;
    if raw.len() > 124 * 1024 {
        return Err(STALE);
    }
    Ok(raw)
}

async fn pinned_authority_sqlx(
    c: &mut SqliteConnection,
    s: &Snapshot,
    prepared: Option<&str>,
) -> Res<String> {
    let ledger = s.ledger.as_ref().ok_or(STALE)?;
    let refs = reference_delivery::approved_sqlx(c, &s.gate.build, &ledger.spec, None)
        .await
        .map_err(|e| match e {
            sqlx::Error::Protocol(_) | sqlx::Error::RowNotFound | sqlx::Error::Decode(_) => STALE,
            _ => DB,
        })?;
    if let Some(context) = prepared {
        let v: Value = serde_json::from_str(context)?;
        if !(refs.is_empty() && v.get("references").is_none())
            && v.get("references") != Some(&serde_json::to_value(&refs)?)
        {
            return Err(STALE);
        }
    }
    Ok(hash(&serde_json::to_vec(&(
        "verify-pinned-v1",
        &s.seal,
        s.input.as_ref(),
        s.reviewer()?,
        refs,
    ))?))
}

pub(super) async fn authority_sqlx(c: &mut SqliteConnection, s: &Snapshot) -> Res<String> {
    pinned_authority_sqlx(c, s, None).await
}

/// Checked in the same transaction as the final verdict. A race that edits or
/// invalidates approved reference bytes cannot publish the older assessment.
pub(super) async fn owns_publication_sqlx(
    c: &mut SqliteConnection,
    s: &Snapshot,
    op: &str,
) -> Res<bool> {
    let frozen: Option<String> = sqlx::query_scalar::<_, Option<String>>(
        "SELECT json_extract(position,'$.authority_revision')
        FROM verify_native_attempts WHERE run_id=?",
    )
    .bind(op)
    .fetch_optional(&mut *c)
    .await?
    .flatten();
    match frozen {
        None => Ok(true), // legacy reviewer or baseline-script-only finding
        Some(frozen) => match authority_sqlx(c, s).await {
            Ok(now) => Ok(now == frozen),
            Err(STALE) => Ok(false),
            Err(error) => Err(error),
        },
    }
}

pub(super) async fn prior_check_sqlx(
    c: &mut reylo::sqlx::SqliteConnection,
    op: &str,
) -> Res<Option<check::Receipt>> {
    let raw: Option<String> = reylo::sqlx::query_scalar(
        "SELECT n.check_json FROM verify_native_successors l
        JOIN verify_native_attempts n ON n.run_id=l.prior WHERE l.successor=?",
    )
    .bind(op)
    .fetch_one(c)
    .await?;
    Ok(raw.as_deref().map(serde_json::from_str).transpose()?)
}

pub(super) struct Dispatch {
    pub plan: NativePlan,
    position: SessionPosition,
    state: ContinuityState,
    delivered: InstructionDelivery,
}

pub(super) async fn prepare(
    svc: &Service,
    snapshot: Snapshot,
    req: &RunRequest,
    descriptor: String,
    context: String,
    check: Option<check::Receipt>,
) -> Res<Dispatch> {
    if req
        .instructions
        .len()
        .saturating_add(context.len())
        .saturating_add(32)
        > 128 * 1024
    {
        return Err(super::Fault("evidence_incomplete"));
    }
    let (run, sel, standing) = (
        req.attempt_id.clone(),
        req.selection.clone(),
        hash(req.instructions.as_bytes()),
    );
    let prompt_revision = hash(req.prompt.as_bytes());
    let review = snapshot.gate.review.clone().ok_or(STALE)?;
    if !super::id(&review) || req.cwd != svc.root.join(format!("verify-session-{review}")) {
        return Err(STALE);
    }
    svc.write(async |c| {
        snapshot.check_sqlx(&mut *c).await?;
        let mine = snapshot.run.as_ref().ok_or(STALE)?;
        if mine.id != run
            || mine.leader
            || mine.state != "running"
            || !snapshot.owns(mine)
            || snapshot.gate.parked
            || mine.reviewer.as_ref() != Some(&sel)
        {
            return Err(STALE);
        }
        let latest: Option<String> = sqlx::query_scalar(
            "SELECT run_id FROM verify_runs WHERE review_id=?
            AND kind='review' AND state IN ('passed','findings') AND dispatch='dispatched' ORDER BY seq DESC LIMIT 1",
        )
        .bind(&review)
        .fetch_optional(&mut *c)
        .await?;
        let pos = SessionPosition {
            role: "verify".into(),
            conversation_id: review.clone(),
            authority_revision: pinned_authority_sqlx(&mut *c, &snapshot, Some(&context)).await?,
            instructions_revision: standing,
            context_revision: hash(&serde_json::to_vec(&(&context, descriptor))?),
            covered_exchange: latest.clone().unwrap_or_default(),
        };
        let mut previous = None;
        let mut previous_pos = None;
        let mut state = ContinuityState::default();
        if let Some(id) = &latest {
            let data: Option<(String, String, String, String)> = sqlx::query_as(
                "SELECT position,checkpoint,continuity,selection FROM verify_native_attempts
                 WHERE run_id=? AND review_id=? AND witness IS NULL AND checkpoint IS NOT NULL AND continuity IS NOT NULL",
            )
            .bind(id)
            .bind(&review)
            .fetch_optional(&mut *c)
            .await?;
            if let Some((p, cp, st, frozen)) = data {
                let p: SessionPosition = serde_json::from_str(&p)?;
                let cp: Checkpoint = serde_json::from_str(&cp)?;
                if p.covered_exchange == *id
                    && p.role == "verify"
                    && p.conversation_id == review
                    && p.authority_revision == pos.authority_revision
                    && frozen == serde_json::to_string(&sel)?
                    && cp.selection == sel
                    && cp.runtime.is_some()
                    && cp.effective_model.is_some()
                {
                    previous = Some(Arc::new(cp));
                    previous_pos = Some(p);
                    state = serde_json::from_str(&st)?;
                }
            }
        }
        let predecessor: Option<String> = sqlx::query_scalar(
            "SELECT prior FROM verify_native_successors WHERE successor=?",
        )
        .bind(&run)
        .fetch_optional(&mut *c)
        .await?;
        let proof = if let Some(prior) = &predecessor {
            let (old, witness, boundary): (String, String, Option<String>) = sqlx::query_as(
                "SELECT position,witness,boundary FROM verify_native_attempts WHERE run_id=? AND review_id=? AND prompt_revision=?",
            )
            .bind(prior)
            .bind(&review)
            .bind(&prompt_revision)
            .fetch_one(&mut *c)
            .await?;
            if serde_json::from_str::<SessionPosition>(&old)? != pos
                || boundary != latest
                || (boundary.is_some() && previous.is_none())
                || !super::recovery::untouched_sqlx(&mut *c, prior).await?
            {
                return Err(STALE);
            }
            Some(serde_json::from_str::<PiPreOffer>(&witness)?)
        } else {
            None
        };
        let d = continuity::delivery(
            previous_pos.as_ref(),
            &pos,
            &state,
            sel.configuration.agent_id != "mistral-vibe",
        );
        let reason = if d == InstructionDelivery::FallbackRefresh {
            if previous_pos
                .as_ref()
                .is_some_and(|p| p.instructions_revision != pos.instructions_revision)
            {
                Some("instructions_changed".to_owned())
            } else {
                state.refresh_reason.clone()
            }
        } else {
            None
        };
        let changed = previous_pos
            .as_ref()
            .is_none_or(|p| p.context_revision != pos.context_revision);
        let plan = NativePlan {
            owner_saves_view: true,
            prior_view: state.model_view.clone(),
            prior_native_prefix: state.native_prefix.clone(),
            refresh_view: state.model_refresh_pending,
            previous,
            required_onboarding_identity: proof,
            delivery: Some(d),
            turn_context: changed.then_some(context),
            refresh_reason: reason,
            ..Default::default()
        };
        sqlx::query(
            "INSERT INTO verify_native_attempts(run_id,review_id,seal,selection,position,boundary,check_json,prompt_revision)
             VALUES(?,?,?,?,?,?,?,?)",
        )
        .bind(&run)
        .bind(&review)
        .bind(&snapshot.seal)
        .bind(serde_json::to_string(&sel)?)
        .bind(serde_json::to_string(&pos)?)
        .bind(&latest)
        .bind(check.as_ref().map(serde_json::to_string).transpose()?)
        .bind(&prompt_revision)
        .execute(&mut *c)
        .await?;
        Ok(Dispatch {
            plan,
            position: pos,
            state,
            delivered: d,
        })
    })
    .await
}

impl Dispatch {
    pub(super) async fn record(
        self,
        svc: &Service,
        run: &str,
        result: &Result<RunCompletion, RunFailure>,
        verdict: bool,
    ) -> Res<()> {
        let id = run.to_owned();
        let witness = match result {
            Err(e)
                if !verdict
                    && e.dispatch == DispatchState::NotDispatched
                    && matches!(
                        e.code,
                        RunErrorCode::Unavailable
                            | RunErrorCode::Protocol
                            | RunErrorCode::Timeout
                            | RunErrorCode::ProviderFailed
                            | RunErrorCode::PolicyUnsupported
                            | RunErrorCode::Cancelled
                    ) =>
            {
                self.plan
                    .stopped_before_offer
                    .get()
                    .map(serde_json::to_string)
                    .transpose()?
            }
            _ => None,
        };
        let completed = if result.is_ok() && verdict {
            self.plan
                .completed
                .get()
                .map(serde_json::to_string)
                .transpose()?
        } else {
            None
        };
        if witness.is_none() && completed.is_none() {
            return Ok(());
        }
        let mut pos = self.position;
        let state = if completed.is_some() {
            pos.covered_exchange = id.clone();
            Some(serde_json::to_string(&continuity::accepted_state(
                &self.state,
                &self.plan,
                self.delivered,
            ))?)
        } else {
            None
        };
        let pos_json = serde_json::to_string(&pos)?;
        svc.write(async |c| {
            let change = sqlx::query(
                "UPDATE verify_native_attempts SET witness=?,checkpoint=?,continuity=?,position=?
                WHERE run_id=? AND witness IS NULL AND checkpoint IS NULL AND EXISTS(
                SELECT 1 FROM verify_runs WHERE run_id=? AND state='running')",
            )
            .bind(&witness)
            .bind(&completed)
            .bind(&state)
            .bind(&pos_json)
            .bind(&id)
            .bind(&id)
            .execute(&mut *c)
            .await?;
            if change.rows_affected() != 1 {
                return Err(STALE);
            }
            Ok(())
        })
        .await
    }
}
