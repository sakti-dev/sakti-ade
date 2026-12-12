use sakti_scheduler::{Mission, Slice, SliceState, schedule};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Graph {
    pub slices: Vec<Declaration>,
}

pub(super) use crate::lifecycle_contract::SliceDeclaration as Declaration;

impl Declaration {
    pub fn scheduled(&self, state: SliceState) -> Slice {
        Slice {
            id: self.id.clone(),
            dependencies: self.depends_on.clone(),
            state,
        }
    }
}

pub(super) fn parse(text: &str, approved: impl Fn(&str) -> bool) -> Option<Graph> {
    if text.len() > 32 * 1024 {
        return None;
    }
    let graph: Graph = serde_json::from_str(text).ok()?;
    // A derived struct decoder also accepts positional arrays. Require objects.
    if serde_json::to_value(&graph).ok()? != serde_json::from_str::<serde_json::Value>(text).ok()?
        || !(1..=64).contains(&graph.slices.len())
        || graph.slices.iter().any(|s| {
            !(1..=64).contains(&s.id.len())
                || !s
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                || !approved(&s.project_id)
                || s.worker
                    .as_ref()
                    .is_some_and(|w| !crate::lifecycle_contract::valid_worker(w))
                || s.title.trim().is_empty()
                || s.title.len() > 128
                || s.objective.trim().is_empty()
                || s.objective.len() > 2048
                || s.depends_on.len() > 32
        })
    {
        return None;
    }
    let mission = Mission {
        id: "submission".to_owned(),
        slices: graph
            .slices
            .iter()
            .map(|s| s.scheduled(SliceState::Pending))
            .collect(),
    };
    // Use the same graph validation for acceptance and scheduling, even with no free slots.
    schedule(&[mission], 0, None).ok()?;
    Some(graph)
}

#[cfg(test)]
mod tests {
    use super::parse;
    use serde_json::json;

    #[test]
    fn exact_objects_bounded_bytes_and_scheduler_validation() {
        let project = "33333333-3333-4333-8333-333333333333";
        let good = json!({
            "id":"_".repeat(64), "project_id":project, "title":"é".repeat(64),
            "objective":"a".repeat(2048), "depends_on":[]
        });
        let valid = |text: &str| parse(text, |id| id == project).is_some();
        let one = json!({"slices":[good]}).to_string();
        assert!(valid(&one));
        assert!(valid(&format!("{one}{}", " ".repeat(32768 - one.len()))));
        assert!(!valid(&format!("{one}{}", " ".repeat(32769 - one.len()))));
        assert!(!valid(&json!([[good]]).to_string()));
        assert!(!valid(&json!({"slices":[good, good]}).to_string()));
        assert!(!valid(&json!({"slices":[]}).to_string()));
        let assigned = |worker: serde_json::Value| {
            let mut slice = good.clone();
            slice["worker"] = worker;
            json!({"slices":[slice]}).to_string()
        };
        let pi = assigned(json!({"agent_id":"pi","model":null,"options":{"thinking":"low"}}));
        assert!(valid(&pi));
        assert!(!valid(&pi.replace(
            r#""thinking":"low""#,
            r#""thinking":"high","thinking":"low""#
        )));
        for bad in [
            json!(null),
            json!(["pi", null, {}]),
            json!({"agent_id":"pi","options":{}}),
            json!({"agent_id":"pi","model":null}),
            json!({"agent_id":"vibe","model":null,"options":{}}),
            json!({"agent_id":"pi","model":null,"options":{"thinking":1}}),
            json!({"agent_id":"pi","model":null,"options":{"permission":"approve"}}),
            json!({"agent_id":"pi","model":null,"options":{"reasoning":"low "}}),
            json!({"agent_id":"pi","model":"é".repeat(129),"options":{}}),
            json!({"agent_id":"pi","model":null,"options":{},"profile_id":null}),
        ] {
            assert!(!valid(&assigned(bad)));
        }
        for (key, value) in [
            ("id", json!("a/b")),
            ("id", json!("a".repeat(65))),
            ("title", json!("é".repeat(65))),
            ("title", json!(" ")),
            ("objective", json!("a".repeat(2049))),
            ("objective", json!("\n")),
            ("depends_on", json!(["missing"])),
            ("branch", json!("main")),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(!valid(&json!({"slices":[bad]}).to_string()), "{key}");
        }
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove("depends_on");
        assert!(!valid(&json!({"slices":[missing]}).to_string()));
    }
}
