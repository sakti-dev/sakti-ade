//! Frozen types shared by the four Mission lifecycle handoffs.
use sakti_protocol::{AgentConfiguration, AgentSelection};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildKey {
    pub mission_id: String,
    pub build_id: String,
    pub spec_revision: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptKey {
    pub build_id: String,
    pub slice_id: String,
    pub attempt_id: String,
    pub project_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletedAttempt {
    pub key: AttemptKey,
    pub base_commit: String,
    pub result_commit: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntegrationReceipt {
    pub key: AttemptKey,
    pub previous_mission_commit: String,
    pub mission_commit: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    AskForApproval,
    AcceptEdits,
    #[default]
    FullAccess,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Prepared,
    Starting,
    Running,
    WaitingPermission,
    Pausing,
    Paused,
    Completed,
    Failed,
    Interrupted,
    Cancelled,
    NeedsAttention,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Build,
    Verify,
    InReview,
    Done,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedProject {
    pub project_id: String,
    pub mission_commit: String,
    pub target_branch: String,
    pub target_commit: String,
    pub merged_commit: Option<String>,
    /// The exact combined target+Mission candidate Verify inspected. Absent
    /// when the target never diverged from the reviewed commit, so older
    /// payloads deserialize unchanged and fast-forward reviews keep their
    /// serialized form. Merge must recompute exactly this commit or refuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_candidate: Option<String>,
}

impl ReviewedProject {
    /// The commit whose tree Merge would deliver: the reviewed combined
    /// candidate when the target diverged, else the reviewed Mission commit.
    /// Every Verify read, diff and approved check must use this commit.
    pub fn read_commit(&self) -> &str {
        self.merge_candidate
            .as_deref()
            .unwrap_or(&self.mission_commit)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewInput {
    pub build: BuildKey,
    pub review_id: String,
    pub round: u32,
    pub projects: Vec<ReviewedProject>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewFinding {
    pub project_id: String,
    pub summary: String,
    pub evidence: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewVerdict {
    Passed { summary: String },
    Findings { findings: Vec<ReviewFinding> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceDeclaration {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub objective: String,
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "declared_worker")]
    pub worker: Option<sakti_protocol::AgentConfiguration>,
}

// Decode a present worker as a required object, not Option: null is not omission.
// Protocol DTOs are more permissive; keep graph-only constraints at this boundary.
fn declared_worker<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<AgentConfiguration>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wire {
        agent_id: String,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        model: Option<String>,
        #[serde(deserialize_with = "unique_options")]
        options: BTreeMap<String, String>,
    }
    struct Object;

    impl<'de> de::Visitor<'de> for Object {
        type Value = Wire;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a Worker configuration object")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            Wire::deserialize(de::value::MapAccessDeserializer::new(map))
        }
    }

    let fields = input.deserialize_map(Object)?;
    Ok(Some(AgentConfiguration {
        agent_id: fields.agent_id,
        model: fields.model,
        options: fields.options,
    }))
}

fn unique_options<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Options;

    impl<'de> de::Visitor<'de> for Options {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object of unique Worker options")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut options = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, String>()? {
                if options.insert(key, value).is_some() {
                    return Err(de::Error::custom("duplicate Worker option"));
                }
            }
            Ok(options)
        }
    }

    input.deserialize_map(Options)
}

fn selection_value(value: &str) -> bool {
    value.len() <= 256
        && !value.is_empty()
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

// The Host only offers reasoning settings, never launch, permission or tool
// switches. Providers must verify the exact model and each value before prompt;
// a cached Agent catalog is neither a current allowlist nor installation proof.
fn option(key: &str) -> bool {
    matches!(
        key,
        "thinking"
            | "reasoning"
            | "reasoning_effort"
            | "reasoning-effort"
            | "thought_level"
            | "thought-level"
            | "thinking_level"
            | "thinkingLevel"
    )
}

pub(crate) fn valid_worker(config: &AgentConfiguration) -> bool {
    matches!(
        config.agent_id.as_str(),
        "mistral-vibe" | "pi" | "codex" | "antigravity"
    ) && config.model.as_deref().is_none_or(selection_value)
        && config.options.len() <= 32
        && config
            .options
            .iter()
            .all(|(k, v)| option(k) && selection_value(v))
}

pub(crate) fn resolve_worker(
    declared: Option<&AgentConfiguration>,
    mission_default: &AgentSelection,
) -> AgentSelection {
    match declared {
        None => mission_default.clone(),
        Some(configuration) => AgentSelection {
            configuration: configuration.clone(),
            profile_id: None,
        },
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestId {
    pub request_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeRequest {
    pub request_id: String,
    pub review_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhaseSnapshot {
    pub build: BuildKey,
    pub phase: Phase,
    pub round: u32,
    pub version: u64,
    pub resume_required: bool,
    pub review_id: Option<String>,
    pub blocker: Option<String>,
}

#[cfg(test)]
mod candidate_wire_tests {
    use super::ReviewedProject;
    use serde_json::json;

    fn pin() -> serde_json::Value {
        json!({
            "project_id":"2c139491-cf7e-495f-8000-000000000004",
            "mission_commit":"b".repeat(40),
            "target_branch":"refs/heads/main",
            "target_commit":"a".repeat(40),
            "merged_commit":null
        })
    }

    #[test]
    fn a_fast_forward_pin_roundtrips_without_a_candidate() {
        let raw = pin().to_string();
        let project: ReviewedProject = serde_json::from_str(&raw).unwrap();
        assert_eq!(project.merge_candidate, None);
        assert_eq!(project.read_commit(), project.mission_commit);
        // Preserving the exact absence keeps every stored digest and receipt
        // byte-stable across a Host upgrade.
        assert_eq!(serde_json::to_string(&project).unwrap(), raw);
    }

    #[test]
    fn a_combined_candidate_is_optional_and_overrides_the_read_commit() {
        let mut raw = pin();
        raw["merge_candidate"] = json!("c".repeat(40));
        let encoded = raw.to_string();
        let project: ReviewedProject = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            project.merge_candidate.as_deref(),
            Some("c".repeat(40).as_str())
        );
        assert_eq!(project.read_commit(), "c".repeat(40));
        assert_eq!(serde_json::to_string(&project).unwrap(), encoded);
    }

    #[test]
    fn unknown_fields_stay_rejected() {
        let mut raw = pin();
        raw["candidate"] = json!("c".repeat(40));
        assert!(serde_json::from_str::<ReviewedProject>(&raw.to_string()).is_err());
    }
}
