use std::collections::HashSet;

use sakti_protocol::{PlanTurn, PlanTurnErrorCode as Code};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{sync::watch, time::Instant};

use super::{store::Store, vibe::TurnFailure};
use crate::projects::git::{self, Candidate, GitCheckout};

const LIST_BYTES: usize = 12 * 1024;
const FILES_PER_PROJECT: usize = 4;
const PROJECT_BYTES: usize = 16 * 1024;
const EVIDENCE_BYTES: usize = 64 * 1024;

pub(super) struct Inventory {
    id: String,
    name: String,
    checkout: GitCheckout,
    files: Vec<Candidate>,
}

pub(super) async fn inventory(
    store: &Store,
    turn: &PlanTurn,
    stop: &watch::Receiver<bool>,
    deadline: Instant,
) -> Result<Vec<Inventory>, TurnFailure> {
    let mut inventory = Vec::with_capacity(turn.project_scope.len());
    for project in &turn.project_scope {
        guard(stop, deadline)?;
        let id = &project.project_id;
        let (root, common) = store
            .location(id.clone())
            .await
            .map_err(|_| Code::HarnessFailed)?;
        let checkout = git_work(id, stop, deadline, move || {
            let checkout = git::checkout(&root).ok()?;
            // A newly nested or replacement checkout must not acquire this Project's identity.
            (checkout.root == root && checkout.common_dir == common).then_some(checkout)
        })
        .await?;
        store
            .pin(turn.request_id.clone(), id.clone(), checkout.commit.clone())
            .await
            .map_err(|_| Code::HarnessFailed)?;
        let pin = checkout.clone();
        let files = git_work(id, stop, deadline, move || git::candidates(&pin).ok()).await?;
        inventory.push(Inventory {
            id: id.clone(),
            name: project.name.clone(),
            checkout,
            files,
        });
    }
    Ok(inventory)
}

pub(super) fn guard(stop: &watch::Receiver<bool>, deadline: Instant) -> Result<(), Code> {
    if *stop.borrow() {
        Err(Code::HostInterrupted)
    } else if Instant::now() >= deadline {
        Err(Code::HarnessTimeout)
    } else {
        Ok(())
    }
}

async fn git_work<T: Send + 'static>(
    id: &str,
    stop: &watch::Receiver<bool>,
    deadline: Instant,
    job: impl FnOnce() -> Option<T> + Send + 'static,
) -> Result<T, TurnFailure> {
    guard(stop, deadline)?;
    // Don't detach a blocking Git subprocess when shutdown arrives.
    let result = tokio::task::spawn_blocking(job).await;
    guard(stop, deadline)?;
    result
        .map_err(|_| Code::HarnessFailed)?
        .ok_or_else(|| TurnFailure::project(id))
}

/// Charge the actual serialized object (including labels, JSON escaping and separators)
/// and retain *exactly* the advertised paths for allowlist lookup in the next phase.
pub(super) fn listing(inventory: &mut [Inventory]) -> Value {
    let mut entries = Vec::with_capacity(inventory.len());
    for repo in inventory {
        let mut entry = json!({
            "project_id": repo.id, "name": repo.name,
            "commit": repo.checkout.commit, "paths": [],
        });
        let mut bytes = entry.to_string().len();
        let mut paths = Vec::new();
        repo.files.retain(|file| {
            let encoded = Value::String(file.path.clone());
            let cost = encoded.to_string().len() + usize::from(!paths.is_empty());
            if paths.len() == 256 || bytes + cost > LIST_BYTES {
                false
            } else {
                bytes += cost;
                paths.push(encoded);
                true
            }
        });
        entry["paths"] = Value::Array(paths);
        entries.push(entry);
    }
    Value::Array(entries)
}

pub(super) fn labels(inventory: &[Inventory]) -> Value {
    Value::Array(
        inventory
            .iter()
            .map(|repo| {
                json!({
                    "project_id": repo.id, "name": repo.name, "commit": repo.checkout.commit,
                })
            })
            .collect(),
    )
}

pub(super) fn has_candidates(inventory: &[Inventory]) -> bool {
    inventory.iter().any(|repo| !repo.files.is_empty())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    files: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedPath {
    project_id: String,
    path: String,
}

struct Excerpt {
    path: String,
    text: String,
}

pub(super) async fn evidence(
    inventory: &[Inventory],
    selection: &str,
    stop: &watch::Receiver<bool>,
    deadline: Instant,
) -> Result<Vec<Value>, TurnFailure> {
    let Ok(selection) = serde_json::from_str::<Selection>(selection) else {
        return Ok(Vec::new());
    };
    // Only an exact match against an advertised candidate can supply an object ID.
    // Never interpret model-provided strings as a filesystem path, revision or Git argument.
    let mut seen = HashSet::new();
    let mut chosen = vec![Vec::new(); inventory.len()];
    for item in selection.files {
        let Ok(item) = serde_json::from_value::<SelectedPath>(item) else {
            continue;
        };
        let Some(index) = inventory.iter().position(|repo| repo.id == item.project_id) else {
            continue;
        };
        if chosen[index].len() >= FILES_PER_PROJECT || !seen.insert((index, item.path.clone())) {
            continue;
        }
        if let Some(file) = inventory[index]
            .files
            .iter()
            .find(|file| file.path == item.path)
        {
            chosen[index].push(Candidate::clone(file));
        }
    }

    let mut excerpts = Vec::with_capacity(inventory.len());
    for (repo, files) in inventory.iter().zip(chosen) {
        let mut selected = Vec::new();
        for file in files {
            let pin = repo.checkout.clone();
            let path = file.path.clone();
            let text = git_work(&repo.id, stop, deadline, move || {
                git::text(&pin, &file).ok()
            })
            .await?;
            if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
                selected.push(Excerpt { path, text });
            }
        }
        excerpts.push(selected);
    }
    let wanted: Vec<_> = excerpts
        .iter()
        .map(|files| {
            files
                .iter()
                .map(|f| f.text.len())
                .sum::<usize>()
                .min(PROJECT_BYTES)
        })
        .collect();
    let mut result = Vec::new();
    for ((repo, files), budget) in inventory
        .iter()
        .zip(excerpts)
        .zip(fair_shares(&wanted, EVIDENCE_BYTES))
    {
        let lengths: Vec<_> = files.iter().map(|file| file.text.len()).collect();
        for (mut file, grant) in files.into_iter().zip(fair_shares(&lengths, budget)) {
            let end = file.text.floor_char_boundary(grant);
            file.text.truncate(end);
            if !file.text.trim().is_empty() {
                result.push(json!({
                    "project_id": repo.id, "name": repo.name,
                    "commit": repo.checkout.commit, "path": file.path, "text": file.text,
                }));
            }
        }
    }
    Ok(result)
}

/// One quantum per eligible participant in each round. A short contribution
/// releases its remaining share for others; large early entries cannot starve later ones.
fn fair_shares(wanted: &[usize], mut budget: usize) -> Vec<usize> {
    let mut shares = vec![0; wanted.len()];
    loop {
        let before = budget;
        for (share, &limit) in shares.iter_mut().zip(wanted) {
            let grant = (limit - *share).min(1024).min(budget);
            *share += grant;
            budget -= grant;
        }
        if budget == 0 || before == budget {
            return shares;
        }
    }
}

/// Read-only toolkit exploration. Reuse the ordinary Exploration's registered
/// worktree identity, pinned Git-object reader and bounded evidence shape. The
/// caller persists the answer under the originating grant after revalidation.
pub(crate) fn toolkit_explore(
    db: &rusqlite::Connection,
    origin: &str,
    mission: Option<&str>,
    projects: &[String],
    question: &str,
) -> rusqlite::Result<Value> {
    use rusqlite::{OptionalExtension, params};
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    if !(1..=8).contains(&projects.len())
        || projects.iter().collect::<HashSet<_>>().len() != projects.len()
        || question.trim().is_empty()
        || question.len() > 2048
        || question.contains('\0')
    {
        return Ok(json!({"error":"invalid"}));
    }
    let plan_scope = if mission.is_none() {
        let row = db
            .query_row(
                "SELECT (SELECT exploration_id FROM explorations WHERE request_id=?1)
             FROM plan_turns WHERE request_id=?1 AND status='running'",
                [origin],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(scope) = row else {
            return Ok(json!({"error":"stale"}));
        };
        scope
    } else {
        None
    };
    let mut pins = Vec::with_capacity(projects.len());
    for id in projects {
        let pin =
            if let Some(mission) = mission {
                let member = db.query_row(
                "SELECT project_json FROM mission_members WHERE mission_id=? AND project_id=?",
                params![mission,id],
                |row| row.get::<_,String>(0),
            ).optional()?;
                let Some(member) = member else {
                    return Ok(json!({"error":"project_not_permitted"}));
                };
                let p = serde_json::from_str::<sakti_protocol::ProposalProject>(&member)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?;
                if p.project_id != *id {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                Some((p.name, p.base_commit))
            } else if let Some(scope) = &plan_scope {
                let pin = db
                    .query_row(
                        "SELECT p.name,p.commit_id FROM exploration_projects p
                 JOIN explorations e USING(exploration_id)
                 WHERE p.exploration_id=? AND p.project_id=? AND e.status='running'",
                        params![scope, id],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                    )
                    .optional()?;
                let Some((name, commit)) = pin else {
                    return Ok(json!({"error":"project_not_permitted"}));
                };
                let Some(commit) = commit else {
                    return Ok(json!({"error":"pin_unavailable","project_id":id}));
                };
                Some((name, commit))
            } else {
                None
            };
        let location = db
            .query_row(
                "SELECT name,root_path,common_dir FROM projects WHERE project_id=?",
                [id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        PathBuf::from(row.get::<_, String>(1)?),
                        PathBuf::from(row.get::<_, String>(2)?),
                    ))
                },
            )
            .optional()?;
        let Some((name, root, common)) = location else {
            return Ok(json!({"error":"project_unavailable","project_id":id}));
        };
        pins.push((id, name, root, common, pin));
    }

    let deadline = Instant::now() + Duration::from_secs(12);
    let terms = question
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| (3..=64).contains(&word.len()))
        .map(str::to_ascii_lowercase)
        .take(16)
        .collect::<HashSet<_>>();
    let mut evidence = Vec::new();
    let mut labels = Vec::new();
    let mut charge = 0;
    let evidence_budget = 18 * 1024 / pins.len();
    for (id, name, root, common, pin) in pins {
        if Instant::now() >= deadline {
            return Ok(json!({"error":"exploration_timeout"}));
        }
        let Ok(mut checkout) = git::checkout(&root) else {
            return Ok(json!({"error":"project_unavailable","project_id":id}));
        };
        if checkout.root != root || checkout.common_dir != common {
            return Ok(json!({"error":"project_unavailable","project_id":id}));
        }
        let name = match pin {
            Some((name, commit)) => {
                checkout.commit = commit;
                name
            }
            None => name,
        };
        let label = json!({"project_id":id,"name":name,"commit":checkout.commit});
        charge += label.to_string().len();
        labels.push(label);
        if Instant::now() >= deadline {
            return Ok(json!({"error":"exploration_timeout"}));
        }
        let Ok(mut files) = git::candidates(&checkout) else {
            return Ok(json!({"error":"project_unavailable","project_id":id}));
        };
        // Prefer deterministic path matches, then ask the same blob reader
        // for a small read-only excerpt. Model text is never a Git argument.
        files.sort_by_cached_key(|candidate| {
            let path = candidate.path.to_ascii_lowercase();
            let matches = terms
                .iter()
                .filter(|word| path.contains(word.as_str()))
                .count();
            (std::cmp::Reverse(matches), candidate.path.clone())
        });
        let mut project_bytes = 0;
        for file in files.iter().take(FILES_PER_PROJECT) {
            if Instant::now() >= deadline {
                return Ok(json!({"error":"exploration_timeout"}));
            }
            let Ok(text) = git::text(&checkout, file) else {
                return Ok(json!({"error":"project_unavailable","project_id":id}));
            };
            let Some(text) = text else { continue };
            let offset = text
                .split_inclusive('\n')
                .scan(0, |n, line| {
                    let start = *n;
                    *n += line.len();
                    Some((start, line))
                })
                .find(|(_, line)| {
                    let line = line.to_ascii_lowercase();
                    terms.iter().any(|word| line.contains(word.as_str()))
                })
                .map_or(0, |(start, _)| start);
            let excerpt = &text[offset..];
            let excerpt = &excerpt[..excerpt.floor_char_boundary(2048)];
            let item = json!({"project_id":id,"name":name,"commit":checkout.commit,
                "path":file.path,"text":excerpt});
            let len = item.to_string().len() + 1;
            if charge + len <= 20 * 1024 && project_bytes + len <= evidence_budget {
                charge += len;
                project_bytes += len;
                evidence.push(item);
            }
        }
    }
    let result = json!({"projects":labels,"evidence":evidence});
    if Instant::now() >= deadline {
        return Ok(json!({"error":"exploration_timeout"}));
    }
    if result.to_string().len() > 24 * 1024 {
        return Ok(json!({"error":"reply_too_large"}));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_are_shared_across_all_eight_projects() {
        assert_eq!(fair_shares(&[16 * 1024; 8], EVIDENCE_BYTES), vec![8192; 8]);
        assert_eq!(fair_shares(&[30, 10, 27000], 2000), vec![30, 10, 1960]);
    }
}
