//! Host-owned allowlist. No workspace discovery, patterns or arbitrary paths.
#![allow(
    dead_code,
    reason = "Opt-in Code Mode launch policy for role migrations"
)]
use super::super::toolkits::codemode::roles::{CodemodeRole, capabilities};
use serde::Deserialize;
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CodexWebSearch {
    Disabled,
    Cached,
    Live,
}
impl CodexWebSearch {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Cached => "cached",
            Self::Live => "live",
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Codex {
    web_search: CodexWebSearch,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pi {
    additive_extensions: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Vibe {
    additive_tools: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NativeToolsConfig {
    version: u32,
    codex: Codex,
    pi: Pi,
    mistral_vibe: Vibe,
}
#[derive(Debug)]
pub(crate) struct EffectiveNativeTools {
    pub(crate) codex_web_search: CodexWebSearch,
    pub(crate) pi_additive_extensions: Vec<String>,
    pub(crate) vibe_additive_tools: Vec<String>,
}
pub(crate) const OVERLAPS: &[&str] = &[
    "bash",
    "shell",
    "read",
    "ls",
    "find",
    "grep",
    "edit",
    "write",
    "move",
    "rm",
    "apply_patch",
    "update_plan",
    "ask_question",
    "request_user_input",
    "task",
    "codemode",
    "sakti_codemode",
    "read_file",
    "write_file",
    "search_replace",
    "todo",
    "ask_user_question",
];
pub(crate) fn valid_names(names: &[String]) -> bool {
    let mut seen = BTreeSet::new();
    names.len() <= 32
        && names.iter().all(|s| {
            s.len() <= 64
                && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                && !OVERLAPS.contains(&s.as_str())
                && seen.insert(s)
        })
}
impl NativeToolsConfig {
    pub(crate) fn bundled() -> Result<Self, &'static str> {
        Self::from_str(include_str!("native_tools.json"))
    }
    pub(crate) fn from_str(s: &str) -> Result<Self, &'static str> {
        let cfg: Self = serde_json::from_str(s).map_err(|_| "invalid native tool configuration")?;
        if cfg.version != 1
            || !valid_names(&cfg.pi.additive_extensions)
            || !valid_names(&cfg.mistral_vibe.additive_tools)
        {
            return Err("invalid native tool allowlist");
        }
        Ok(cfg)
    }
    pub(crate) fn effective_for_role(&self, role: CodemodeRole) -> EffectiveNativeTools {
        // A Worker never exports a direct provider tool alongside its Host bridge.
        let enabled =
            capabilities(role).allow_additive_native_tools && role != CodemodeRole::BuildWorker;
        EffectiveNativeTools {
            codex_web_search: if enabled {
                self.codex.web_search
            } else {
                CodexWebSearch::Disabled
            },
            pi_additive_extensions: if enabled {
                self.pi.additive_extensions.clone()
            } else {
                Vec::new()
            },
            vibe_additive_tools: if enabled {
                self.mistral_vibe.additive_tools.clone()
            } else {
                Vec::new()
            },
        }
    }
}
