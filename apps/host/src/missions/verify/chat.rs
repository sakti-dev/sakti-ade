//! Run-scoped review questions. Only the normal Verify pump dispatches. The
//! inbox is deliberately outside Snapshot equality: appending while the reviewer
//! is reading evidence must not revoke its lease. A claimed question is inside it.
use rusqlite::{Connection, OptionalExtension, params};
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
    fn build(&self, db: &Connection) -> Res<String> {
        store::mission_exists(db, &self.mission_id)?;
        let (build, public): (String, bool) = db
            .query_row(
                "SELECT v.build_id,r.kind='review' AND a.run_id IS NULL AND n.successor IS NULL
                 FROM verify_runs r JOIN lifecycle_reviews v USING(review_id)
                 JOIN build_authorizations b USING(build_id)
                 LEFT JOIN verify_chat_attempts a USING(run_id)
                 LEFT JOIN verify_native_successors n ON n.successor=r.run_id
                 WHERE b.mission_id=? AND v.review_id=? AND r.run_id=?",
                params![self.mission_id, self.review_id, self.run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Fault("review_not_found"))?;
        public.then_some(build).ok_or(STALE)
    }

    fn active(&self, db: &Connection, build: &str) -> Res<Option<Snapshot>> {
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM lifecycle_state WHERE build_id=? AND review_id=?
             AND phase='verify' AND blocker IS NULL AND resume_required=0)",
            params![build, self.review_id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
        Ok(store::load(db, &self.mission_id)?.filter(|s| {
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

    fn replay(&self, db: &Connection, request: &SendMessage) -> Res<Option<Message>> {
        let old: Option<(String, String, String, String)> = db
            .query_row(
                "SELECT b.mission_id,v.review_id,m.run_id,m.text FROM verify_chat_messages m
                 JOIN verify_runs r USING(run_id) JOIN lifecycle_reviews v USING(review_id)
                 JOIN build_authorizations b USING(build_id) WHERE m.request_id=?",
                [&request.request_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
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
        self.messages(db, 0, 1, Some(&request.request_id))?
            .pop()
            .map(Some)
            .ok_or(DB)
    }

    // Same BEGIN IMMEDIATE as store::finish. Replay first, even if a
    // concurrent submission won and published during the Git read.
    pub(super) fn accept(
        &self,
        db: &Connection,
        request: &SendMessage,
        before: Option<&Snapshot>,
    ) -> Res<(bool, Message)> {
        if let Some(old) = self.replay(db, request)? {
            return Ok((false, old));
        }
        let now = self.active(db, &self.build(db)?)?.ok_or(STALE)?;
        if !before.is_some_and(|s| unchanged(s, &now)) {
            return Err(STALE);
        }
        let selection = now.reviewer()?;
        db.execute(
            "INSERT INTO verify_chat_messages(run_id,sequence,request_id,text,seal,selection_json)
             SELECT ?1,coalesce(max(sequence),0)+1,?2,?3,?4,?5
             FROM verify_chat_messages WHERE run_id=?1",
            params![
                self.run_id,
                request.request_id,
                request.text,
                now.seal.as_ref().ok_or(STALE)?,
                serde_json::to_string(selection)?
            ],
        )?;
        Ok((true, self.replay(db, request)?.ok_or(DB)?))
    }

    // Each retry gets a fresh journal row. Project the newest attempt only,
    // retaining every prior partial transcript and dispatch receipt on disk.
    fn messages(
        &self,
        db: &Connection,
        after: i64,
        limit: u32,
        request: Option<&str>,
    ) -> Res<Vec<Message>> {
        let mut q = db.prepare(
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
        )?;
        let mut rows = q.query(params![self.run_id, after, request, limit])?;
        let mut messages = Vec::new();
        while let Some(r) = rows.next()? {
            let state: Option<String> = r.get(3)?;
            let text: Option<String> = r.get(4)?;
            let active = r.get::<_, bool>(6)?;
            let latest: String = r.get(7)?;
            let (status, error_code) = match state.as_deref() {
                Some("passed" | "findings") => ("completed", None),
                Some("failed") => ("failed", r.get(5)?),
                Some("interrupted") => ("interrupted", r.get(5)?),
                _ if !active || (state.is_some() && !r.get::<_, bool>(9)?) => {
                    ("interrupted", Some("stale_state".into()))
                }
                None if matches!(latest.as_str(), "failed" | "interrupted") => {
                    ("interrupted", r.get(8)?)
                }
                Some("running") => ("running", None),
                None | Some("queued") => ("queued", None),
                _ => return Err(DB),
            };
            let text = text.unwrap_or_default();
            messages.push(Message {
                sequence: r.get(0)?,
                request_id: r.get(1)?,
                text: r.get(2)?,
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
        let check = target.clone();
        let before = self
            .db(false, move |db| check.active(db, &check.build(db)?))
            .await?;
        let observed = match before {
            Some(s) => inspected(self, s).await,
            None => None,
        };
        self.db(false, move |db| {
            let build_id = target.build(db)?;
            let can_send = match observed {
                Some(s) => target
                    .active(db, &build_id)?
                    .is_some_and(|n| unchanged(&s, &n)),
                None => false,
            };
            let mut messages = target.messages(db, after, limit + 1, None)?;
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
        let (target, request, before) = self
            .db(false, move |db| {
                let before = if let Some(old) = target.replay(db, &request)? {
                    Err(old)
                } else {
                    Ok(target.active(db, &target.build(db)?)?.ok_or(STALE)?)
                };
                Ok((target, request, before))
            })
            .await?;
        let before = match before {
            Err(old) => return Ok((false, old)),
            Ok(s) => inspected(self, s).await,
        };
        self.db(true, move |db| target.accept(db, &request, before.as_ref()))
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

pub(super) fn assigned(db: &Connection, s: &Snapshot) -> Res<Option<FollowUp>> {
    let run = s.run.as_ref().ok_or(DB)?;
    let mut stmt = db.prepare(
        "SELECT a.root_run_id,a.ordinal,a.prior_json,m.text,m.selection_json,m.seal,
                origin.review_id,base.review_id,origin.kind,base.kind,c.receipt_json
         FROM verify_chat_attempts a JOIN verify_chat_messages m USING(ordinal)
         JOIN verify_runs origin ON origin.run_id=m.run_id
         JOIN verify_runs base ON base.run_id=a.root_run_id
         LEFT JOIN verify_check_receipts c ON c.run_id=base.run_id WHERE a.run_id=?",
    )?;
    let mut rows = stmt.query([&run.id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let rid = s.gate.review.as_deref().ok_or(DB)?;
    let prior = review::parse(&row.get::<_, String>(2)?).ok_or(DB)?;
    let frozen: AgentSelection = serde_json::from_str(&row.get::<_, String>(4)?)?;
    // Keep the row loadable on drift: normal invalidation must still be
    // able to retire the journal owner, but may not dispatch or publish.
    let authorized = row.get::<_, String>(6)? == rid
        && row.get::<_, String>(7)? == rid
        && row.get::<_, String>(8)? == "review"
        && row.get::<_, String>(9)? == "review"
        && Some(row.get::<_, String>(5)?) == s.seal
        && review::valid(&prior, s.input.as_ref().ok_or(DB)?)
        && s.reviewer().is_ok_and(|current| current == &frozen);
    Ok(Some(FollowUp {
        authorized,
        root: row.get(0)?,
        ordinal: row.get(1)?,
        text: row.get(3)?,
        prior,
        receipt: row
            .get::<_, Option<String>>(10)?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?,
    }))
}

pub(super) fn next(db: &Connection, rid: &str) -> Res<Option<i64>> {
    Ok(db
        .query_row(
            "SELECT m.ordinal FROM verify_chat_messages m
             JOIN verify_runs o ON o.run_id=m.run_id
             WHERE o.review_id=? AND NOT EXISTS (
                 SELECT 1 FROM verify_chat_attempts a JOIN verify_runs r USING(run_id)
                 WHERE a.ordinal=m.ordinal AND r.review_id=o.review_id AND r.kind='review'
                   AND r.dispatch='dispatched' AND r.state IN ('passed','findings'))
             ORDER BY m.ordinal LIMIT 1",
            [rid],
            |r| r.get(0),
        )
        .optional()?)
}

pub(super) fn bind(
    db: &Connection,
    attempt: &str,
    root: &str,
    ordinal: i64,
    prior: &ReviewVerdict,
) -> Res<()> {
    db.execute(
        "INSERT INTO verify_chat_attempts(run_id,root_run_id,ordinal,prior_json)
         VALUES(?,?,?,?)",
        params![attempt, root, ordinal, serde_json::to_string(prior)?],
    )?;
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
