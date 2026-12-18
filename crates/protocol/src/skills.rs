use serde::{Deserialize, Serialize};

pub const MANAGED_SKILLS_PATH: &str = "/v1/skills/managed";
pub const LOCAL_SKILLS_PATH: &str = "/v1/skills/local";

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalSkill {
    pub id: String,
    pub source: Option<String>,
    pub slug: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LocalSkills {
    pub skills: Vec<LocalSkill>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ManagedSkill {
    pub id: String,
    pub source: String,
    pub slug: String,
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ManagedSkills {
    pub skills: Vec<ManagedSkill>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InstallSkill {
    pub source: String,
    pub slug: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetSkillEnabled {
    pub enabled: bool,
}
