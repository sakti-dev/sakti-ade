use std::collections::{HashMap, HashSet};

use crate::{GraphError, Mission};

// All indices are Mission-local. Hash tables are used only for lookup; the input
// order of Missions, slices and dependencies determines every traversal.
type Edges = Vec<Vec<usize>>;

pub(super) fn validate(missions: &[Mission]) -> Result<Vec<Edges>, GraphError> {
    let mut ids = HashSet::with_capacity(missions.len());
    for mission in missions {
        if !ids.insert(mission.id.as_str()) {
            return Err(GraphError::DuplicateMission {
                mission_id: mission.id.clone(),
            });
        }
    }
    missions.iter().map(resolve).collect()
}

fn resolve(mission: &Mission) -> Result<Edges, GraphError> {
    let mut ids = HashMap::with_capacity(mission.slices.len());
    for (index, slice) in mission.slices.iter().enumerate() {
        if ids.insert(slice.id.as_str(), index).is_some() {
            return Err(GraphError::DuplicateSlice {
                mission_id: mission.id.clone(),
                slice_id: slice.id.clone(),
            });
        }
    }

    let mut edges = Vec::with_capacity(mission.slices.len());
    // Each source index is a fresh stamp, so no per-slice clearing or scans.
    let mut seen_from = vec![None; mission.slices.len()];
    for (source, slice) in mission.slices.iter().enumerate() {
        let mut targets = Vec::with_capacity(slice.dependencies.len());
        for dependency in &slice.dependencies {
            let Some(&target) = ids.get(dependency.as_str()) else {
                return Err(GraphError::UnknownDependency {
                    mission_id: mission.id.clone(),
                    slice_id: slice.id.clone(),
                    dependency_id: dependency.clone(),
                });
            };
            if seen_from[target] == Some(source) {
                return Err(GraphError::DuplicateDependency {
                    mission_id: mission.id.clone(),
                    slice_id: slice.id.clone(),
                    dependency_id: dependency.clone(),
                });
            }
            seen_from[target] = Some(source);
            targets.push(target);
        }
        edges.push(targets);
    }
    check_cycles(mission, &edges)?;
    Ok(edges)
}

#[derive(Clone, Copy)]
enum Visit {
    Unseen,
    Active(usize),
    Done,
}

// Each active node remembers its stack position. An edge to an active node
// closes exactly that suffix of the path, not the dependents leading into it.
// Each edge is visited once; deep graphs consume heap, not the call stack.
fn check_cycles(mission: &Mission, edges: &Edges) -> Result<(), GraphError> {
    let mut state = vec![Visit::Unseen; edges.len()];
    let mut path = Vec::new();
    for (root, dependencies) in edges.iter().enumerate() {
        if !matches!(state[root], Visit::Unseen) {
            continue;
        }
        state[root] = Visit::Active(0);
        path.push((root, dependencies.iter()));
        while let Some((node, remaining)) = path.last_mut() {
            let Some(&next) = remaining.next() else {
                state[*node] = Visit::Done;
                path.pop();
                continue;
            };
            match state[next] {
                Visit::Unseen => {
                    state[next] = Visit::Active(path.len());
                    path.push((next, edges[next].iter()));
                }
                Visit::Active(first) => {
                    let slice_ids = path[first..]
                        .iter()
                        .map(|(i, _)| mission.slices[*i].id.clone())
                        .collect();
                    return Err(GraphError::Cycle {
                        mission_id: mission.id.clone(),
                        slice_ids,
                    });
                }
                Visit::Done => {}
            }
        }
    }
    Ok(())
}
