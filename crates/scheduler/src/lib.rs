//! Pure recommendations for a Host-wide snapshot of schedulable Missions.
//! The caller, not this crate, owns authorization and atomic Worker claims.

mod graph;

use std::collections::VecDeque;

/// Slice IDs are opaque and local to one Mission. Dependencies retain declaration order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    pub id: String,
    pub dependencies: Vec<String>,
    pub state: SliceState,
}

/// Store slices in their original scheduling order, not sorted by ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mission {
    pub id: String,
    pub slices: Vec<Slice>,
}

/// Only an integrated result satisfies a dependency. Only a starting or running
/// Worker occupies a slot. Pause/approval states require a confirmed stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceState {
    Pending,
    Starting,
    Running,
    AwaitingIntegration,
    Integrated,
    Failed,
    Interrupted,
    Paused,
    WaitingForApproval,
    ResumeReady,
    Cancelled,
    IntegrationConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    StartNew,
    ResumeExisting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub mission_id: String,
    pub slice_id: String,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitReason {
    Prerequisites(Vec<String>),
    Capacity,
    RetryRequired,
    ResumeRequired,
    ApprovalRequired,
    IntegrationRequired,
    ConflictRecoveryRequired,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub mission_id: String,
    pub slice_id: String,
    pub reason: WaitReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    /// Grants are in claim order. Waiting entries stay in snapshot order.
    pub grants: Vec<Grant>,
    pub waiting: Vec<Waiting>,
    /// Preserves the caller's cursor, even a removed ID, when nothing was granted.
    pub last_granted_mission: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    DuplicateMission {
        mission_id: String,
    },
    DuplicateSlice {
        mission_id: String,
        slice_id: String,
    },
    UnknownDependency {
        mission_id: String,
        slice_id: String,
        dependency_id: String,
    },
    DuplicateDependency {
        mission_id: String,
        slice_id: String,
        dependency_id: String,
    },
    /// One closed dependency path, in traversal order, without repeating its first ID.
    Cycle {
        mission_id: String,
        slice_ids: Vec<String>,
    },
}

/// Evaluate one snapshot without modifying it. Supply Missions in creation order.
/// Claim a recommendation against current state before acting on it. A second
/// call with unchanged inputs returns the same recommendations, not new claims.
pub fn schedule(
    missions: &[Mission],
    worker_limit: usize,
    last_granted_mission: Option<&str>,
) -> Result<Schedule, GraphError> {
    let graphs = graph::validate(missions)?;
    let mut free = worker_limit;
    let mut waiting = Vec::new();
    let mut ready = Vec::with_capacity(missions.len());
    for (mission, edges) in missions.iter().zip(graphs) {
        let mut queue = VecDeque::new();
        for (slice, dependencies) in mission.slices.iter().zip(edges) {
            let reason = match slice.state {
                SliceState::Starting | SliceState::Running => {
                    free = free.saturating_sub(1);
                    continue;
                }
                SliceState::Integrated => continue,
                SliceState::Failed | SliceState::Cancelled => WaitReason::RetryRequired,
                SliceState::Interrupted => WaitReason::ResumeRequired,
                SliceState::WaitingForApproval => WaitReason::ApprovalRequired,
                SliceState::AwaitingIntegration => WaitReason::IntegrationRequired,
                SliceState::IntegrationConflict => WaitReason::ConflictRecoveryRequired,
                SliceState::Paused => WaitReason::Paused,
                SliceState::Pending | SliceState::ResumeReady => {
                    let unmet: Vec<_> = dependencies
                        .into_iter()
                        .map(|i| &mission.slices[i])
                        .filter(|s| s.state != SliceState::Integrated)
                        .map(|s| s.id.clone())
                        .collect();
                    if unmet.is_empty() {
                        let action = if slice.state == SliceState::Pending {
                            Action::StartNew
                        } else {
                            Action::ResumeExisting
                        };
                        // Reserve the wait position now; a grant removes it later.
                        queue.push_back((waiting.len(), action));
                        WaitReason::Capacity
                    } else {
                        WaitReason::Prerequisites(unmet)
                    }
                }
            };
            waiting.push(Some(Waiting {
                mission_id: mission.id.clone(),
                slice_id: slice.id.clone(),
                reason,
            }));
        }
        ready.push(queue);
    }

    // Rotate before dropping blocked Missions: the cursor itself may be blocked.
    let cursor = last_granted_mission.and_then(|id| missions.iter().position(|m| m.id == id));
    if let Some(index) = cursor {
        ready.rotate_left(index + 1);
    }
    let mut ring: VecDeque<_> = ready.into_iter().filter(|q| !q.is_empty()).collect();
    let mut grants = Vec::new();
    while free > 0 {
        let Some(mut queue) = ring.pop_front() else {
            break;
        };
        let (index, action) = queue
            .pop_front()
            .expect("only nonempty queues enter the ring");
        let entry = waiting[index]
            .take()
            .expect("each candidate is queued once");
        grants.push(Grant {
            mission_id: entry.mission_id,
            slice_id: entry.slice_id,
            action,
        });
        free -= 1;
        if !queue.is_empty() {
            ring.push_back(queue);
        }
    }

    let cursor = grants
        .last()
        .map(|g| g.mission_id.as_str())
        .or(last_granted_mission);
    Ok(Schedule {
        last_granted_mission: cursor.map(str::to_owned),
        grants,
        waiting: waiting.into_iter().flatten().collect(),
    })
}
