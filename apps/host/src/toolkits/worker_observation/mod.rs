//! `worker.list`, `worker.status` and `worker.read`: one read-only observation
//! surface shared by the Captain and the Build Leader.
//!
//! The projection is built from evidence the two roles already own — the
//! accepted Work Slice graph, the Worker attempt journals, and the subagent run
//! journals. It never copies a second lifecycle state machine, never opens,
//! retries, cancels or reconciles a Worker, and never touches completion
//! delivery: a repeated read returns the same page and writes nothing.
//!
//! Authority is re-derived on every call, never taken from the arguments:
//!
//! * `Scope::Plan` (Captain) — its own subagents, plus Workers of Missions whose
//!   members are all registered and inside the caller's explicit Project scope.
//!   An empty or unparsable Project scope authorizes no Mission, so only the
//!   Captain's own children remain visible.
//! * `Scope::Specify` (Build Leader) — its own subagents, plus Workers of the one
//!   Mission the live specify turn belongs to, plus the Explore records that
//!   Mission explicitly linked. A link crosses the Captain boundary: it names
//!   the exact Worker and pins one attempt, so the Leader reads the same
//!   evidence its Captain did rather than a newer execution.
//! * Every other scope, an unproven parent turn, an unknown Worker and a Worker
//!   of another Mission all return the same `denied` page, so a leaked
//!   identifier reveals nothing.
//!
//! A Worker is a logical identity: the Work Slice ID for Build (stable across
//! retries, model switches and Leader takeovers) and the subagent run ID for
//! Explore. `attempt_id` names one execution, and a paged read stays pinned to
//! the attempt it started with because the attempt is inside the cursor.
//!
//! Result size: one page is measured against the serialized response, so it
//! always fits the existing Code Mode tool-result budget.
use crate::db::{self, activity::Scope};
use cursor::Binding;
use reylo::sqlx::{self, Connection as _, SqliteConnection};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::Path;

mod build;
mod cursor;
mod explore;
mod scope;

/// The Captain's durable conversation ID, as in `plan::codemode`.
pub(super) const CAPTAIN_CONVERSATION: &str = "captain";
/// The existing Code Mode tool-result budget.
const RESULT_LIMIT: usize = 32 * 1024;
/// One page of report text before the serialized envelope is measured.
const PAGE_TARGET: usize = 12 * 1024;
const LIST_PAGE: usize = 20;
const MAX_SELECTOR: usize = 512;
const MAX_ID: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    List,
    Status,
    Read,
}

impl Op {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "worker.list" => Some(Self::List),
            "worker.status" => Some(Self::Status),
            "worker.read" => Some(Self::Read),
            _ => None,
        }
    }
}

/// A bounded pre-dispatch provider retry that still owns the Worker's turn.
#[derive(Clone)]
pub(super) struct Retry {
    attempt_number: i64,
    not_before_ms: i64,
    state: String,
    failure_code: String,
}

impl Retry {
    fn value(&self) -> Value {
        json!({
            "attempt_number": self.attempt_number,
            "not_before_ms": self.not_before_ms,
            "state": self.state,
            "failure_code": self.failure_code,
        })
    }
}

fn id<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).filter(|value| {
        !value.is_empty()
            && value.len() <= MAX_ID
            && !value.contains('\0')
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    })
}

fn keys<'a>(args: &'a Value, allowed: &[&str]) -> Option<&'a Map<String, Value>> {
    let map = args.as_object()?;
    map.keys()
        .all(|key| allowed.contains(&key.as_str()))
        .then_some(map)
}

fn exact(args: &Value, keys: &[&str]) -> bool {
    args.as_object()
        .is_some_and(|map| map.len() == keys.len() && keys.iter().all(|k| map.contains_key(*k)))
}

/// Read-only, one transaction, no lock and no write.
///
/// Expected denials and stale selectors are ordinary results; `Err` means only
/// that the Host store could not be opened or read.
pub(crate) async fn observe(
    root: &Path,
    scope: Scope,
    parent_turn: &str,
    mission: Option<&str>,
    projects: &[String],
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let Some(op) = Op::parse(name) else {
        return Ok(json!({"error":"invalid_selector"}));
    };
    if !valid(op, &args) {
        return Ok(json!({"error":"invalid_selector"}));
    }
    let file = root.join("host.sqlite3");
    let meta = tokio::fs::symlink_metadata(&file)
        .await
        .map_err(|_| "store_unavailable".to_owned())?;
    if !meta.is_file() {
        return Err("store_unavailable".into());
    }
    let mut db = db::connect_sqlite(&file, db::Policy::Observation)
        .await
        .map_err(|_| "store_unavailable".to_owned())?;
    let mut tx = db
        .begin()
        .await
        .map_err(|_| "store_unavailable".to_owned())?;
    let viewer = scope::resolve(&mut tx, scope, parent_turn, mission, projects)
        .await
        .map_err(|_| "store_unavailable".to_owned())?;
    let Some(viewer) = viewer else {
        return Ok(json!({"error":"denied"}));
    };
    // Stable across turns so a later authorized turn may continue a page.
    let binding = Binding::new(viewer.kind.key(), viewer.conversation.as_deref());
    let result = match op {
        Op::List => list(&mut tx, &viewer, &binding, &args).await,
        Op::Status => status(&mut tx, &viewer, &args).await,
        Op::Read => read(&mut tx, &viewer, &binding, &args).await,
    }
    .map_err(|_| "store_unavailable".to_owned())?;
    tx.commit()
        .await
        .map_err(|_| "store_unavailable".to_owned())?;
    Ok(measure(result))
}

fn valid(op: Op, args: &Value) -> bool {
    let cursor = || match args.get("cursor") {
        None => Some(()),
        Some(Value::String(cursor)) => {
            (!cursor.is_empty() && cursor.len() <= MAX_SELECTOR && !cursor.contains('\0'))
                .then_some(())
        }
        Some(_) => None,
    };
    match op {
        Op::List => keys(args, &["cursor"]).is_some() && cursor().is_some(),
        Op::Status => exact(args, &["worker_id"]) && id(args, "worker_id").is_some(),
        Op::Read => {
            keys(args, &["worker_id", "attempt_id", "cursor"]).is_some()
                && id(args, "worker_id").is_some()
                && (args.get("attempt_id").is_none() || id(args, "attempt_id").is_some())
                && cursor().is_some()
        }
    }
}

fn cursor_arg(args: &Value) -> Option<&str> {
    args.get("cursor").and_then(Value::as_str)
}

/// Keep every page inside the existing Code Mode budget, even when JSON
/// escaping inflates the text.
fn measure(value: Value) -> Value {
    if value.to_string().len() <= RESULT_LIMIT {
        return value;
    }
    json!({"error":"reply_too_large"})
}

/// A Worker the caller may observe, before paging.
struct Entry {
    bucket: u8,
    /// Ascending sort key: most recently observed first.
    activity: i64,
    id: String,
    value: Value,
    started_ms: Option<i64>,
    last_activity_ms: Option<i64>,
    active: bool,
}

impl Entry {
    fn new(
        id: String,
        value: Value,
        state: &str,
        started_ms: Option<i64>,
        last_activity_ms: Option<i64>,
    ) -> Self {
        let active = !matches!(state, "completed" | "failed" | "interrupted" | "cancelled");
        Self {
            bucket: u8::from(!active),
            activity: -last_activity_ms.or(started_ms).unwrap_or(0),
            id,
            value,
            started_ms,
            last_activity_ms,
            active,
        }
    }
}

async fn list(
    db: &mut SqliteConnection,
    viewer: &scope::Viewer,
    binding: &Binding,
    args: &Value,
) -> sqlx::Result<Value> {
    let resume = match cursor_arg(args) {
        Some(cursor) => match cursor::resume_list(binding, cursor) {
            Some(resume) => Some((
                u8::try_from(resume.bucket).unwrap_or(u8::MAX),
                resume.activity,
                resume.worker,
            )),
            None => return Ok(json!({"error":"stale_cursor"})),
        },
        None => None,
    };
    let mut entries = Vec::new();
    if viewer.all() {
        build_entries(db, viewer, &mut entries).await?;
    }
    if let Some(conversation) = &viewer.conversation {
        explore_entries(db, viewer, conversation, &mut entries).await?;
    }
    // Deterministic order: open work first, then the most recently observed.
    entries.sort_by(|a, b| {
        (a.bucket, a.activity, a.id.as_str()).cmp(&(b.bucket, b.activity, b.id.as_str()))
    });
    let mut page: Vec<Entry> = entries
        .into_iter()
        .filter(|entry| match &resume {
            None => true,
            Some((bucket, activity, worker)) => {
                (entry.bucket, entry.activity, entry.id.as_str())
                    > (*bucket, *activity, worker.as_str())
            }
        })
        .take(LIST_PAGE + 1)
        .collect();
    let more = page.len() > LIST_PAGE;
    page.truncate(LIST_PAGE);
    let next = more.then(|| {
        let last = page.last().expect("a full page has a last entry");
        cursor::list(binding, u32::from(last.bucket), last.activity, &last.id)
    });
    let mut workers = Vec::with_capacity(page.len());
    for entry in page {
        let mut item = entry.value;
        item["started_ms"] = json!(entry.started_ms);
        item["last_activity_ms"] = json!(entry.last_activity_ms);
        item["active"] = json!(entry.active);
        workers.push(item);
    }
    Ok(json!({"workers":workers,"next_cursor":next}))
}

async fn build_entries(
    db: &mut SqliteConnection,
    viewer: &scope::Viewer,
    out: &mut Vec<Entry>,
) -> sqlx::Result<()> {
    let slices = build::slices(db, &viewer.missions).await?;
    let mut builds: Vec<String> = slices.iter().map(|s| s.build.clone()).collect();
    builds.sort();
    builds.dedup();
    let evidence = build::evidence(db, &builds).await?;
    let mut attempts: Vec<String> = evidence.values().map(|e| e.attempt.clone()).collect();
    attempts.extend(slices.iter().filter_map(|s| s.reservation.clone()));
    let retries = build::retries(db, &attempts).await?;
    for slice in slices {
        if slice.retired {
            continue;
        }
        let current = evidence.get(&(slice.build.clone(), slice.slice.clone()));
        let attempt = current
            .map(|e| e.attempt.clone())
            .or_else(|| slice.reservation.clone());
        let retry = attempt.as_deref().and_then(|id| retries.get(id));
        let state = build::state(&slice, current, retry);
        out.push(Entry::new(
            slice.worker.clone(),
            json!({
                "worker_id": slice.worker,
                "kind": "build",
                "title": slice.title,
                "state": state,
                "mission_id": slice.mission,
                "slice_id": slice.slice,
                "attempt_id": attempt,
            }),
            state,
            current.and_then(|e| e.started_ms),
            current.and_then(|e| e.last_activity_ms),
        ));
    }
    Ok(())
}

async fn explore_entries(
    db: &mut SqliteConnection,
    viewer: &scope::Viewer,
    conversation: &str,
    out: &mut Vec<Entry>,
) -> sqlx::Result<()> {
    // A Mission's explicit link crosses the Captain boundary and pins one
    // attempt, so it is the authority for that Worker even when the caller also
    // owns the child journal.
    let linked = match viewer.mission() {
        Some(mission) => explore::linked_runs(db, mission).await?,
        None => Vec::new(),
    };
    let linked_ids: HashSet<String> = linked.iter().map(|run| run.id.clone()).collect();
    let own = explore::runs(db, viewer.kind.parent_scope(), &viewer.parent, conversation).await?;
    let mut runs = linked;
    runs.extend(own.into_iter().filter(|run| !linked_ids.contains(&run.id)));
    let ids: Vec<String> = runs.iter().map(|r| r.id.clone()).collect();
    let retries = explore::retries(db, &ids).await?;
    for run in runs {
        let observed = explore::state(&run);
        // A pending retry targets the child's current attempt, never a pinned
        // older one.
        let retry = retries.get(&run.id).filter(|_| !run.pinned);
        let state = if explore::active(observed) && retry.is_some() {
            "retrying"
        } else {
            observed
        };
        let mission = if run.pinned {
            viewer
                .mission()
                .map_or(Value::Null, |mission| json!(mission))
        } else {
            Value::Null
        };
        out.push(Entry::new(
            run.id.clone(),
            json!({
                "worker_id": run.id,
                "kind": run.preset,
                "title": run.title,
                "state": state,
                "mission_id": mission,
                "slice_id": Value::Null,
                "attempt_id": run.attempt,
            }),
            state,
            Some(run.started_ms),
            run.ended_ms,
        ));
    }
    Ok(())
}

fn report_summary(text: Option<&str>) -> Value {
    json!({"available": text.is_some(), "bytes": text.map_or(0, str::len)})
}

async fn status(
    db: &mut SqliteConnection,
    viewer: &scope::Viewer,
    args: &Value,
) -> sqlx::Result<Value> {
    let selector = id(args, "worker_id").unwrap_or_default();
    match resolve(db, viewer, selector).await? {
        Some(Source::Build(slice)) => {
            let evidence = build::evidence(db, &[slice.build.clone()]).await?;
            let current = evidence.get(&(slice.build.clone(), slice.slice.clone()));
            let attempt = current
                .map(|e| e.attempt.clone())
                .or_else(|| slice.reservation.clone());
            let retry = build::retries(db, attempt.as_slice()).await?;
            let retry = attempt.as_deref().and_then(|a| retry.get(a));
            let state = build::state(&slice, current, retry);
            let provider = match attempt.as_deref() {
                Some(attempt) => build::selection(db, attempt).await?,
                None => None,
            };
            let progress = match attempt.as_deref() {
                Some(attempt) => build::progress(db, attempt).await?,
                None => None,
            };
            let text = match attempt.as_deref() {
                Some(attempt) => build::report(db, attempt).await?.map(|(text, _)| text),
                None => None,
            };
            Ok(json!({
                "worker_id": slice.worker,
                "kind": "build",
                "title": slice.title,
                "state": state,
                "active": build::active(state),
                "mission_id": slice.mission,
                "slice_id": slice.slice,
                "project_id": slice.project,
                "attempt_id": attempt,
                "provider": provider_value(provider),
                "started_ms": current.and_then(|e| e.started_ms),
                "last_activity_ms": current.and_then(|e| e.last_activity_ms),
                "observed_at_ms": db::activity::now(),
                "progress": progress,
                "blocker": build::blocker(&slice, current, state),
                "retry": retry.map(Retry::value),
                "integration": build::integration(current),
                "takeover": current.and_then(|e| e.takeover.as_deref()).map(|state| json!({
                    "owner": "leader",
                    "state": state,
                })),
                "report": report_summary(text.as_deref()),
            }))
        }
        Some(Source::Explore(run)) => {
            let retries = explore::retries(db, &[run.id.clone()]).await?;
            // A pending retry targets the child's current attempt, never a
            // pinned older one.
            let retry = retries.get(&run.id).filter(|_| !run.pinned);
            let observed = explore::state(&run);
            let state = if explore::active(observed) && retry.is_some() {
                "retrying"
            } else {
                observed
            };
            let mission = if run.pinned {
                viewer
                    .mission()
                    .map_or(Value::Null, |mission| json!(mission))
            } else {
                Value::Null
            };
            let progress = explore::progress(db, &run).await?;
            let text = explore::report(db, &run).await?.map(|(text, _)| text);
            Ok(json!({
                "worker_id": run.id,
                "kind": run.preset,
                "title": run.title,
                "state": state,
                "active": explore::active(state),
                "mission_id": mission,
                "slice_id": Value::Null,
                "project_id": Value::Null,
                "attempt_id": run.attempt,
                "provider": provider_value(explore::selection(&run)),
                "started_ms": run.started_ms,
                "last_activity_ms": run.ended_ms,
                "observed_at_ms": db::activity::now(),
                "progress": progress,
                "blocker": explore::blocker(&run, state),
                "retry": retry.map(Retry::value),
                "integration": Value::Null,
                "takeover": Value::Null,
                "report": report_summary(text.as_deref()),
            }))
        }
        None => Ok(json!({"error":"denied"})),
    }
}

async fn read(
    db: &mut SqliteConnection,
    viewer: &scope::Viewer,
    binding: &Binding,
    args: &Value,
) -> sqlx::Result<Value> {
    let selector = id(args, "worker_id").unwrap_or_default();
    let selected_attempt = id(args, "attempt_id");
    let resume = match cursor_arg(args) {
        Some(cursor) => match cursor::resume_read(binding, cursor) {
            Some(resume)
                if resume.worker == selector
                    && selected_attempt.is_none_or(|attempt| resume.attempt == attempt) =>
            {
                Some(resume)
            }
            _ => return Ok(json!({"error":"stale_cursor"})),
        },
        None => None,
    };
    let Some(source) = resolve(db, viewer, selector).await? else {
        return Ok(json!({"error":"denied"}));
    };
    let requested_attempt = resume
        .as_ref()
        .map(|page| page.attempt.as_str())
        .or(selected_attempt);
    let (worker, attempt, report, diagnostic) = match &source {
        Source::Build(slice) => {
            let attempt = match requested_attempt {
                Some(attempt) => Some(attempt.to_owned()),
                None => current_attempt(db, slice).await?,
            };
            let Some(attempt) = attempt else {
                return Ok(json!({"error":"no_attempt"}));
            };
            if !owns_attempt(db, slice, &attempt).await? {
                return Ok(json!({"error":"stale_cursor"}));
            }
            let report = build::report(db, &attempt).await?;
            // A terminal preview is not a report: its failure stays a separate
            // fact beside the text, never inside it.
            let diagnostic = match &report {
                Some((_, "partial_output")) => {
                    let evidence = build::evidence(db, &[slice.build.clone()]).await?;
                    evidence
                        .get(&(slice.build.clone(), slice.slice.clone()))
                        .filter(|evidence| evidence.attempt == attempt)
                        .and_then(build::diagnostic)
                        .map(|code| json!({"code":build::known_code(code)}))
                }
                _ => None,
            };
            (slice.worker.clone(), attempt, report, diagnostic)
        }
        Source::Explore(run) => {
            // A linked record pins exactly one execution: a caller-supplied
            // attempt never redirects it, and a cursor issued for another
            // attempt stays stale rather than splicing two sources.
            let attempt = if run.pinned {
                if resume
                    .as_ref()
                    .is_some_and(|page| page.attempt != run.attempt)
                {
                    return Ok(json!({"error":"stale_cursor"}));
                }
                run.attempt.clone()
            } else {
                requested_attempt.unwrap_or(&run.attempt).to_owned()
            };
            if !owns_child(db, &run.id, &attempt).await? {
                return Ok(json!({"error":"stale_cursor"}));
            }
            let report = explore::report_for(db, &run.id, &attempt).await?;
            (run.id.clone(), attempt, report, None)
        }
    };
    let Some((text, label)) = report else {
        // The attempt exists but has produced no report or preview yet.
        return Ok(json!({
            "worker_id": worker,
            "attempt_id": attempt,
            "source": Value::Null,
            "text": "",
            "truncated": false,
            "next_cursor": Value::Null,
        }));
    };
    let start = usize::try_from(resume.as_ref().map_or(0, |resume| resume.offset)).unwrap_or(0);
    let fingerprint = cursor::digest(&text);
    if let Some(resume) = &resume
        && resume.digest != fingerprint
    {
        // The source changed under the cursor. Never splice two texts.
        return Ok(json!({"error":"stale_cursor"}));
    }
    let Some(mut end) = cursor::page_end(&text, start as u64, PAGE_TARGET) else {
        return Ok(json!({"error":"stale_cursor"}));
    };
    loop {
        // Escaping can shrink an otherwise final page, so `truncated` is
        // recomputed from the page actually returned.
        let more = end < text.len();
        let next = more.then(|| cursor::read(binding, &worker, &attempt, end as u64, &fingerprint));
        let value = json!({
            "worker_id": worker,
            "attempt_id": attempt,
            "source": label,
            "diagnostic": diagnostic,
            "text": text.get(start..end).unwrap_or_default(),
            "truncated": more,
            "next_cursor": next,
        });
        if value.to_string().len() <= RESULT_LIMIT || end <= start + 1 {
            return Ok(value);
        }
        end = shrink(&text, start, end);
    }
}

/// Halve a page on a character boundary, never past its start.
fn shrink(text: &str, start: usize, end: usize) -> usize {
    if end <= start + 1 {
        return end;
    }
    let mut next = start + (end - start) / 2;
    while next > start && !text.is_char_boundary(next) {
        next -= 1;
    }
    next.max(start + 1)
}

enum Source {
    Build(build::Slice),
    Explore(explore::Run),
}

/// Exactly one visible Worker may answer an identifier. Two matches, or none,
/// are indistinguishable from a Worker that does not exist.
async fn resolve(
    db: &mut SqliteConnection,
    viewer: &scope::Viewer,
    selector: &str,
) -> sqlx::Result<Option<Source>> {
    if selector.is_empty() {
        return Ok(None);
    }
    let build = if viewer.all() {
        build::slices(db, &viewer.missions)
            .await?
            .into_iter()
            .find(|slice| slice.worker == selector && !slice.retired)
    } else {
        None
    };
    let explore = if build.is_some() {
        None
    } else {
        // An explicit Mission link is the authority for its Worker, so it is
        // proven first and its pinned attempt wins over a newer one.
        let linked = match viewer.mission() {
            Some(mission) => explore::linked_run(db, mission, selector).await?,
            None => None,
        };
        match (linked, viewer.conversation.as_deref()) {
            (Some(run), _) => Some(run),
            (None, Some(conversation)) => {
                explore::run(
                    db,
                    viewer.kind.parent_scope(),
                    &viewer.parent,
                    conversation,
                    selector,
                )
                .await?
            }
            (None, None) => None,
        }
    };
    Ok(match (build, explore) {
        (Some(slice), _) => Some(Source::Build(slice)),
        (None, Some(run)) => Some(Source::Explore(run)),
        (None, None) => None,
    })
}

async fn current_attempt(
    db: &mut SqliteConnection,
    slice: &build::Slice,
) -> sqlx::Result<Option<String>> {
    let current: Option<String> = sqlx::query_scalar(
        "SELECT attempt_id FROM lifecycle_current_workers WHERE build_id=? AND slice_id=?",
    )
    .bind(&slice.build)
    .bind(&slice.slice)
    .fetch_optional(&mut *db)
    .await?;
    Ok(current.or_else(|| slice.reservation.clone()))
}

async fn owns_attempt(
    db: &mut SqliteConnection,
    slice: &build::Slice,
    attempt: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM lifecycle_worker_attempts
              WHERE attempt_id=?1 AND build_id=?2 AND slice_id=?3)
             OR EXISTS(SELECT 1 FROM slice_attempts
              WHERE attempt_id=?1 AND build_id=?2 AND slice_id=?3)",
    )
    .bind(attempt)
    .bind(&slice.build)
    .bind(&slice.slice)
    .fetch_one(&mut *db)
    .await
}

async fn owns_child(db: &mut SqliteConnection, child: &str, attempt: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM subagent_attempts WHERE attempt_id=? AND child_id=?)",
    )
    .bind(attempt)
    .bind(child)
    .fetch_one(&mut *db)
    .await
}

fn provider_value(provider: Option<(String, Option<String>)>) -> Value {
    provider.map_or(
        Value::Null,
        |(agent_id, model)| json!({"agent_id":agent_id,"model":model}),
    )
}

/// The opaque Worker ID a Build caller must pass, for focused tests only.
#[cfg(test)]
pub(crate) fn worker_id_for(mission: &str, slice: &str) -> String {
    build::worker_id(mission, slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observable_identity_is_the_same_token_the_projection_reports() {
        assert_eq!(worker_id_for("m", "api"), build::worker_id("m", "api"));
    }

    #[test]
    fn selectors_are_exact_and_bounded() {
        assert!(valid(Op::List, &json!({})));
        assert!(valid(Op::List, &json!({"cursor":"v1.l.x"})));
        assert!(!valid(Op::List, &json!({"worker_id":"api"})));
        assert!(!valid(Op::List, &json!({"cursor":""})));
        assert!(!valid(Op::List, &json!({"cursor":1})));
        assert!(valid(Op::Status, &json!({"worker_id":"api"})));
        assert!(!valid(Op::Status, &json!({})));
        assert!(!valid(Op::Status, &json!({"worker_id":"","cursor":null})));
        assert!(valid(Op::Read, &json!({"worker_id":"api"})));
        assert!(valid(
            Op::Read,
            &json!({"worker_id":"api","cursor":"v1.r.x"})
        ));
        assert!(!valid(
            Op::Read,
            &json!({"worker_id":"api","mission_id":"m"})
        ));
        assert!(!valid(Op::Read, &json!({"worker_id":["api"]})));
        assert!(!valid(Op::Read, &json!({"worker_id":"../../etc"})));
        assert!(Op::parse("worker.list").is_some() && Op::parse("worker.evict").is_none());
    }

    #[test]
    fn pages_shrink_without_replying_with_an_oversized_envelope() {
        assert_eq!(shrink("abcdefgh", 0, 8), 4);
        assert_eq!(shrink("abcdefgh", 4, 8), 6);
        assert_eq!(shrink("abcdefgh", 7, 8), 8);
        assert_eq!(measure(json!({"text":"x"})), json!({"text":"x"}));
        assert_eq!(
            measure(json!({"text":"x".repeat(RESULT_LIMIT)})),
            json!({"error":"reply_too_large"})
        );
    }

    #[test]
    fn open_work_sorts_before_finished_work() {
        let open = Entry::new("b".into(), json!({}), "running", None, Some(5));
        let done = Entry::new("a".into(), json!({}), "completed", None, Some(9));
        let mut entries = vec![done, open];
        entries.sort_by(|a, b| {
            (a.bucket, a.activity, a.id.as_str()).cmp(&(b.bucket, b.activity, b.id.as_str()))
        });
        assert_eq!(entries[0].id, "b");
        assert_eq!(entries[0].activity, -5);
        assert!(entries[0].active && !entries[1].active);
    }
}
