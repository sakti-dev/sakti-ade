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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_are_shared_across_all_eight_projects() {
        assert_eq!(fair_shares(&[16 * 1024; 8], EVIDENCE_BYTES), vec![8192; 8]);
        assert_eq!(fair_shares(&[30, 10, 27000], 2000), vec![30, 10, 1960]);
    }
}
