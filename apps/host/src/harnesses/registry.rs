use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

pub(super) const BASELINE: &str =
    include_str!("../../../../contracts/agents/registry-baseline.json");

#[derive(Deserialize)]
struct Registry {
    agents: Vec<Record>,
}
#[derive(Deserialize)]
pub(super) struct Record {
    pub id: String,
    pub name: String,
    pub version: String,
    pub distribution: Distribution,
}
#[derive(Deserialize)]
pub(super) struct Distribution {
    pub binary: Option<BTreeMap<String, Binary>>,
    pub npx: Option<Package>,
}
#[derive(Deserialize)]
pub(super) struct Package {
    pub package: String,
}
#[derive(Deserialize)]
pub(super) struct Binary {
    pub archive: String,
    pub cmd: String,
    pub sha256: String,
    #[serde(default)]
    pub args: Vec<String>,
}
impl Record {
    pub fn key(&self) -> &str {
        self.id.strip_suffix("-acp").unwrap_or(&self.id)
    }
    pub fn binary(&self) -> Option<&Binary> {
        self.distribution.binary.as_ref()?.get(&format!(
            "{}-{}",
            if cfg!(target_os = "macos") {
                "darwin"
            } else {
                std::env::consts::OS
            },
            std::env::consts::ARCH
        ))
    }
    pub fn command(&self) -> &str {
        if self.key() == "mistral-vibe" {
            "vibe-acp"
        } else if let Some(bin) = self.binary() {
            bin.cmd.trim_start_matches("./")
        } else {
            &self.id
        }
    }
}
pub(super) fn records() -> &'static [Record] {
    static REGISTRY: LazyLock<Registry> =
        LazyLock::new(|| serde_json::from_str(BASELINE).expect("frozen registry JSON"));
    &REGISTRY.agents
}
pub(super) fn get(key: &str) -> Option<&'static Record> {
    records().iter().find(|r| r.key() == key)
}
