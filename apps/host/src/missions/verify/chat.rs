//! Run-scoped review questions. Only the normal Verify pump dispatches. The
//! inbox is deliberately outside Snapshot equality: appending while the reviewer
//! is reading evidence must not revoke its lease. A claimed question is inside it.
use reylo::sqlx::{self, Row as _, SqliteConnection};
use sakti_protocol::AgentSelection;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::{
    DB, Fault, INVALID, Res, STALE, Service, check, git, id, review,
    store::{self, Run, Snapshot},
};
use crate::lifecycle_contract::ReviewVerdict;

#[derive(Clone, Deserialize)]
pub(super) struct Target {
    #[serde(rename = "id")]
    mission_id: String,
    review_id: String,
    run_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SendMessage {
    request_id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Page {
    after_sequence: Option<u64>,
    limit: Option<u32>,
}

#[derive(Serialize)]
pub(super) struct Transcript {
    mission_id: String,
    build_id: String,
    review_id: String,
    run_id: String,
    can_send: bool,
    messages: Vec<Message>,
    next_cursor: Option<u64>,
}

#[derive(Serialize)]
pub(super) struct Message {
    sequence: u64,
    request_id: String,
    text: String,
    status: &'static str,
    reply_text: String,
    error_code: Option<String>,
}

impl Target {
    fn validate(&self) -> Res<()> {
        if !id(&self.mission_id) || !id(&self.review_id) || !id(&self.run_id) {
            return Err(INVALID);
        }
        Ok(())
    }

    // Historical containment is independent of the current delivery gate.
    async fn build_sqlx(&self, db: &mut SqliteConnection) -> Res<String> {
        store::mission_exists_sqlx(&mut *db, &self.mission_id).await?;
        let (build, public): (String, bool) = sqlx::query_as(
            "SELECT v.build_id,r.kind='review' AND a.run_id IS NULL AND n.successor IS NULL
             FROM verify_runs r JOIN lifecycle_reviews v USING(review_id)
             JOIN build_authorizations b USING(build_id)
             LEFT JOIN verify_chat_attempts a USING(run_id)
             LEFT JOIN verify_native_successors n ON n.successor=r.run_id
             WHERE b.mission_id=? AND v.review_id=? AND r.run_id=?",
        )
        .bind(&self.mission_id)
        .bind(&self.review_id)
        .bind(&self.run_id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Fault("review_not_found"))?;
        public.then_some(build).ok_or(STALE)
    }

    async fn active_sqlx(&self, db: &mut SqliteConnection, build: &str) -> Res<Option<Snapshot>> {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=? AND review_id=?
             AND phase='verify' AND blocker IS NULL AND resume_required=0)",
        )
        .bind(build)
        .bind(&self.review_id)
        .fetch_one(&mut *db)
        .await?;
        if !active {
            return Ok(None);
        }
        Ok(store::load_sqlx(&mut *db, &self.mission_id)
            .await?
            .filter(|s| {
                s.gate.build == build
                    && s.gate.review.as_ref() == Some(&self.review_id)
                    && !s.gate.parked
                    && s.reviewer().is_ok_and(review::valid_selection)
                    && s.run.as_ref().is_some_and(|r| {
                        !r.leader
                            && s.owns(r)
                            && matches!(r.state.as_str(), "queued" | "running")
                            && r.follow_up.as_ref().is_none_or(|q| q.authorized)
                            && root(r) == self.run_id
                    })
            }))
    }

    async fn replay_sqlx(
        &self,
        db: &mut SqliteConnection,
        request: &SendMessage,
    ) -> Res<Option<Message>> {
        let old: Option<(String, String, String, String)> = sqlx::query_as(
            "SELECT b.mission_id,v.review_id,m.run_id,m.text FROM verify_chat_messages m
             JOIN verify_runs r USING(run_id) JOIN lifecycle_reviews v USING(review_id)
             JOIN build_authorizations b USING(build_id) WHERE m.request_id=?",
        )
        .bind(&request.request_id)
        .fetch_optional(&mut *db)
        .await?;
        let Some((mission, review, run, text)) = old else {
            return Ok(None);
        };
        if mission != self.mission_id
            || review != self.review_id
            || run != self.run_id
            || text != request.text
        {
            return Err(Fault("idempotency_conflict"));
        }
        self.messages_sqlx(&mut *db, 0, 1, Some(&request.request_id))
            .await?
            .pop()
            .map(Some)
            .ok_or(DB)
    }

    // Same BEGIN IMMEDIATE as store::finish. Replay first, even if a
    // concurrent submission won and published during the Git read.
    pub(super) async fn accept_sqlx(
        &self,
        db: &mut SqliteConnection,
        request: &SendMessage,
        before: Option<&Snapshot>,
    ) -> Res<(bool, Message)> {
        if let Some(old) = self.replay_sqlx(&mut *db, request).await? {
            return Ok((false, old));
        }
        let build = self.build_sqlx(&mut *db).await?;
        let now = self.active_sqlx(&mut *db, &build).await?.ok_or(STALE)?;
        if !before.is_some_and(|s| unchanged(s, &now)) {
            return Err(STALE);
        }
        let selection = now.reviewer()?;
        sqlx::query(
            "INSERT INTO verify_chat_messages(run_id,sequence,request_id,text,seal,selection_json)
             SELECT ?1,coalesce(max(sequence),0)+1,?2,?3,?4,?5
             FROM verify_chat_messages WHERE run_id=?1",
        )
        .bind(&self.run_id)
        .bind(&request.request_id)
        .bind(&request.text)
        .bind(now.seal.as_ref().ok_or(STALE)?)
        .bind(serde_json::to_string(selection)?)
        .execute(&mut *db)
        .await?;
        Ok((true, self.replay_sqlx(&mut *db, request).await?.ok_or(DB)?))
    }

    // Each retry gets a fresh journal row. Project the newest attempt only,
    // retaining every prior partial transcript and dispatch receipt on disk.
    async fn messages_sqlx(
        &self,
        db: &mut SqliteConnection,
        after: i64,
        limit: u32,
        request: Option<&str>,
    ) -> Res<Vec<Message>> {
        let rows = sqlx::query(
            "SELECT m.sequence,m.request_id,m.text,r.state,r.partial_text,r.error_code,
                    s.review_id IS v.review_id AND s.phase='verify' AND v.verdict_json IS NULL,
                    latest.state,latest.error_code,r.run_id IS latest.run_id
             FROM verify_chat_messages m JOIN verify_runs origin ON origin.run_id=m.run_id
             JOIN lifecycle_reviews v ON v.review_id=origin.review_id
             JOIN lifecycle_state s ON s.build_id=v.build_id
             JOIN verify_runs latest ON latest.seq=(
                 SELECT max(seq) FROM verify_runs WHERE review_id=v.review_id)
             LEFT JOIN verify_chat_attempts a ON a.id=(
                 SELECT max(id) FROM verify_chat_attempts WHERE ordinal=m.ordinal)
             LEFT JOIN verify_runs r ON r.run_id=a.run_id
             WHERE m.run_id=?1 AND m.sequence>?2 AND (?3 IS NULL OR m.request_id=?3)
             ORDER BY m.sequence LIMIT ?4",
        )
        .bind(&self.run_id)
        .bind(after)
        .bind(request)
        .bind(limit)
        .fetch_all(&mut *db)
        .await?;
        let mut messages = Vec::new();
        for r in rows {
            let state: Option<String> = r.try_get(3)?;
            let text: Option<String> = r.try_get(4)?;
            let active: bool = r.try_get(6)?;
            let latest: String = r.try_get(7)?;
            let (status, error_code) = match state.as_deref() {
                Some("passed" | "findings") => ("completed", None),
                Some("failed") => ("failed", r.try_get(5)?),
                Some("interrupted") => ("interrupted", r.try_get(5)?),
                _ if !active || (state.is_some() && !r.try_get::<bool, _>(9)?) => {
                    ("interrupted", Some("stale_state".into()))
                }
                None if matches!(latest.as_str(), "failed" | "interrupted") => {
                    ("interrupted", r.try_get(8)?)
                }
                Some("running") => ("running", None),
                None | Some("queued") => ("queued", None),
                _ => return Err(DB),
            };
            let text = text.unwrap_or_default();
            let sequence = u64::try_from(r.try_get::<i64, _>(0)?).map_err(|_| DB)?;
            messages.push(Message {
                sequence,
                request_id: r.try_get(1)?,
                text: r.try_get(2)?,
                status,
                reply_text: if review::safe(&text) {
                    text
                } else {
                    "[redacted]".into()
                },
                error_code,
            });
        }
        Ok(messages)
    }
}

async fn inspected(service: &Service, before: Snapshot) -> Option<Snapshot> {
    let (_keep, stop) = watch::channel(false);
    let pins = git::inspect(&service.root, &before, &stop).await.ok()?;
    before.matches(&pins).then_some(before)
}

// A queued run may have been claimed, or the next internal check scheduled,
// while Git was inspected. Neither changes the public run or its authority.
fn unchanged(before: &Snapshot, now: &Snapshot) -> bool {
    before.gate == now.gate
        && before.ledger == now.ledger
        && before.input == now.input
        && before.seal == now.seal
        && before.run.as_ref().map(root) == now.run.as_ref().map(root)
        && before.run.as_ref().map(|r| &r.reviewer) == now.run.as_ref().map(|r| &r.reviewer)
}

impl Service {
    pub(super) async fn transcript(&self, target: Target, page: Page) -> Res<Transcript> {
        target.validate()?;
        let limit = page.limit.unwrap_or(25).min(100);
        if limit == 0 {
            return Err(INVALID);
        }
        let after = i64::try_from(page.after_sequence.unwrap_or(0)).unwrap_or(i64::MAX);
        let before = self
            .read(async |db| {
                let build = target.build_sqlx(&mut *db).await?;
                target.active_sqlx(db, &build).await
            })
            .await?;
        let observed = match before {
            Some(s) => inspected(self, s).await,
            None => None,
        };
        self.read(async |db| {
            let build_id = target.build_sqlx(&mut *db).await?;
            let can_send = match observed {
                Some(s) => target
                    .active_sqlx(&mut *db, &build_id)
                    .await?
                    .is_some_and(|n| unchanged(&s, &n)),
                None => false,
            };
            let mut messages = target.messages_sqlx(db, after, limit + 1, None).await?;
            let next_cursor = if messages.len() > limit as usize {
                messages.pop();
                Some(messages.last().ok_or(DB)?.sequence)
            } else {
                None
            };
            Ok(Transcript {
                mission_id: target.mission_id,
                build_id,
                review_id: target.review_id,
                run_id: target.run_id,
                can_send,
                messages,
                next_cursor,
            })
        })
        .await
    }

    pub(super) async fn send_message(
        &self,
        target: Target,
        request: SendMessage,
    ) -> Res<(bool, Message)> {
        target.validate()?;
        if !id(&request.request_id) || request.text.trim().is_empty() {
            return Err(INVALID);
        }
        if request.text.len() > 8192 {
            return Err(Fault("request_too_large"));
        }
        let before = self
            .read(async |db| {
                if let Some(old) = target.replay_sqlx(&mut *db, &request).await? {
                    Ok(Err(old))
                } else {
                    let build = target.build_sqlx(&mut *db).await?;
                    Ok(Ok(target.active_sqlx(db, &build).await?.ok_or(STALE)?))
                }
            })
            .await?;
        let before = match before {
            Err(old) => return Ok((false, old)),
            Ok(s) => inspected(self, s).await,
        };
        self.write(async |db| target.accept_sqlx(db, &request, before.as_ref()).await)
            .await
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct FollowUp {
    pub root: String,
    pub ordinal: i64,
    pub text: String,
    pub prior: ReviewVerdict,
    pub receipt: Option<check::Receipt>,
    pub authorized: bool,
}

pub(super) fn root(run: &Run) -> &str {
    run.follow_up.as_ref().map_or_else(
        || run.logical_root.as_deref().unwrap_or(&run.id),
        |q| q.root.as_str(),
    )
}

pub(super) async fn assigned_sqlx(
    db: &mut SqliteConnection,
    s: &Snapshot,
) -> Res<Option<FollowUp>> {
    let run = s.run.as_ref().ok_or(DB)?;
    let row = sqlx::query(
        "SELECT a.root_run_id,a.ordinal,a.prior_json,m.text,m.selection_json,m.seal,
                origin.review_id,base.review_id,origin.kind,base.kind,c.receipt_json
         FROM verify_chat_attempts a JOIN verify_chat_messages m USING(ordinal)
         JOIN verify_runs origin ON origin.run_id=m.run_id
         JOIN verify_runs base ON base.run_id=a.root_run_id
         LEFT JOIN verify_check_receipts c ON c.run_id=base.run_id WHERE a.run_id=?",
    )
    .bind(&run.id)
    .fetch_optional(&mut *db)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let rid = s.gate.review.as_deref().ok_or(DB)?;
    let prior = review::parse(&row.try_get::<String, _>(2)?).ok_or(DB)?;
    let frozen: AgentSelection = serde_json::from_str(&row.try_get::<String, _>(4)?)?;
    // Keep the row loadable on drift: normal invalidation must still be
    // able to retire the journal owner, but may not dispatch or publish.
    let authorized = row.try_get::<String, _>(6)? == rid
        && row.try_get::<String, _>(7)? == rid
        && row.try_get::<String, _>(8)? == "review"
        && row.try_get::<String, _>(9)? == "review"
        && Some(row.try_get::<String, _>(5)?) == s.seal
        && review::valid(&prior, s.input.as_ref().ok_or(DB)?)
        && s.reviewer().is_ok_and(|current| current == &frozen);
    Ok(Some(FollowUp {
        authorized,
        root: row.try_get(0)?,
        ordinal: row.try_get(1)?,
        text: row.try_get(3)?,
        prior,
        receipt: row
            .try_get::<Option<String>, _>(10)?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?,
    }))
}

pub(super) async fn next_sqlx(db: &mut SqliteConnection, rid: &str) -> Res<Option<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT m.ordinal FROM verify_chat_messages m
         JOIN verify_runs o ON o.run_id=m.run_id
         WHERE o.review_id=? AND NOT EXISTS (
             SELECT 1 FROM verify_chat_attempts a JOIN verify_runs r USING(run_id)
             WHERE a.ordinal=m.ordinal AND r.review_id=o.review_id AND r.kind='review'
               AND r.dispatch='dispatched' AND r.state IN ('passed','findings'))
         ORDER BY m.ordinal LIMIT 1",
    )
    .bind(rid)
    .fetch_optional(&mut *db)
    .await?)
}

pub(super) async fn bind_sqlx(
    db: &mut SqliteConnection,
    attempt: &str,
    root: &str,
    ordinal: i64,
    prior: &ReviewVerdict,
) -> Res<()> {
    sqlx::query(
        "INSERT INTO verify_chat_attempts(run_id,root_run_id,ordinal,prior_json)
         VALUES(?,?,?,?)",
    )
    .bind(attempt)
    .bind(root)
    .bind(ordinal)
    .bind(serde_json::to_string(prior)?)
    .execute(&mut *db)
    .await?;
    Ok(())
}

// Never let a subsequent pass erase a finding. The transcript of each check
// remains independently available; cap the combined verdict just like a single
// response rather than truncating findings or inventing an approving summary.
pub(super) fn combine(run: &Run, mut verdict: ReviewVerdict) -> Option<ReviewVerdict> {
    if let Some(FollowUp {
        prior: ReviewVerdict::Findings { findings },
        ..
    }) = &run.follow_up
    {
        let mut all = findings.clone();
        if let ReviewVerdict::Findings { findings } = verdict {
            for finding in findings {
                if !all.contains(&finding) {
                    all.push(finding);
                }
            }
        }
        verdict = ReviewVerdict::Findings { findings: all };
    }
    (serde_json::to_vec(&verdict).ok()?.len() <= 32768).then_some(verdict)
}
