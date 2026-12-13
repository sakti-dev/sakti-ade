use super::{CREATE, REQUEST};
use serde_json::{Value, json};

pub(super) fn create_mission() -> Value {
    let lines = json!({
        "type":"array","maxItems":32,
        "items":{"type":"string","minLength":1,"maxLength":2048}
    });
    let mut criteria = lines.clone();
    criteria["minItems"] = json!(1);
    json!({
        "name":CREATE,
        "description":"Stage a draft for human review. Use explicit Projects and full refs/heads/ names. Never approve or run the Mission.",
        "inputSchema":{
            "type":"object","additionalProperties":false,
            "required":["brief","projects","leader_selection"],
            "properties":{
                "brief":{
                    "type":"object","additionalProperties":false,
                    "required":["title","objective","constraints","acceptance_criteria","exploration_ids"],
                    "properties":{
                        "title":{"type":"string","minLength":1,"maxLength":128},
                        "objective":{"type":"string","minLength":1,"maxLength":8192},
                        "constraints":lines,
                        "acceptance_criteria":criteria,
                        "exploration_ids":{
                            "type":"array","maxItems":1,"items":{"type":"string","format":"uuid"}
                        }
                    }
                },
                "projects":{
                    "type":"array","minItems":1,"maxItems":8,"uniqueItems":true,
                    "items":{
                        "type":"object","additionalProperties":false,
                        "required":["project_id","base_branch"],
                        "properties":{
                            "project_id":{"type":"string","format":"uuid"},
                            "base_branch":{"type":"string","pattern":"^refs/heads/.+","maxLength":255}
                        }
                    }
                },
                "leader_selection":{
                    "type":["null","object"],"additionalProperties":false,
                    "required":["configuration","profile_id"],
                    "properties":{
                        "profile_id":{"type":["null","string"],"format":"uuid"},
                        "configuration":{
                            "type":"object","additionalProperties":false,
                            "required":["agent_id","model","options"],
                            "properties":{
                                "agent_id":{"type":"string","pattern":"^[a-z][a-z0-9-]{0,63}$"},
                                "model":{"type":["null","string"],"maxLength":256},
                                "options":{"type":"object","maxProperties":32,
                                    "additionalProperties":{"type":"string","maxLength":256}}
                            }
                        }
                    }
                }
            }
        }
    })
}

pub(super) fn request_build_approval(revision: u32) -> Value {
    json!({
        "name":REQUEST,
        "description":"Request review of this saved revision. Does not approve, start Build or submit a graph.",
        "inputSchema":{
            "type":"object","additionalProperties":false,"required":["revision"],
            "properties":{"revision":{"type":"integer","const":revision}}
        }
    })
}
