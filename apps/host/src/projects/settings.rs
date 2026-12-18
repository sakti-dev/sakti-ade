//! Repository-owned script configuration, shared by Onboarding and Scripts.
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    pub scripts: Vec<Script>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Script {
    pub name: String,
    pub command: String,
    pub mode: Mode,
    pub cwd: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Task,
    Service,
}

impl Settings {
    pub(crate) fn read(source: &str) -> Option<Self> {
        let raw: serde_json::Value = serde_json::from_str(source).ok()?;
        let scripts = raw.get("scripts")?;
        let mut entries = Vec::new();
        let mut add = |name: Option<&str>, entry: &serde_json::Value| {
            let Some(name) = name.map(str::trim) else {
                return;
            };
            let Some(command) = entry
                .as_str()
                .or_else(|| entry["command"].as_str())
                .map(str::trim)
            else {
                return;
            };
            entries.push(Script {
                name: name.to_owned(),
                command: command.to_owned(),
                mode: if entry["mode"].as_str() == Some("service") {
                    Mode::Service
                } else {
                    Mode::Task
                },
                cwd: entry["cwd"].as_str().unwrap_or(".").to_owned(),
            });
        };
        if let Some(array) = scripts.as_array() {
            for entry in array.iter().take(32) {
                add(entry["name"].as_str(), entry);
            }
        } else {
            for (name, entry) in scripts.as_object()?.iter().take(32) {
                add(Some(name), entry);
            }
        }
        let settings = Self { scripts: entries };
        settings.valid().then_some(settings)
    }

    pub(crate) fn valid(&self) -> bool {
        let mut names = std::collections::BTreeSet::new();
        self.scripts.len() <= 32
            && self.scripts.iter().all(|s| {
                !s.name.trim().is_empty()
                    && s.name.len() <= 96
                    && !s.name.chars().any(char::is_control)
                    && !s.command.trim().is_empty()
                    && s.command.len() <= 2048
                    && !s.command.contains('\0')
                    && !s.cwd.is_empty()
                    && s.cwd.len() <= 512
                    && Path::new(&s.cwd).components().all(|component| {
                        matches!(component, Component::CurDir | Component::Normal(_))
                    })
                    && names.insert(s.name.as_str())
            })
    }
}
