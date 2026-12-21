//! Prompt projection only. No shell execution or authorization here.
use super::{CodemodePortConfig, ToolDoc};
use crate::plan::native::{TurnView, ViewReceipt};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

// Proleptic Gregorian civil date (March-based era). UTC everywhere; no local TZ,
// child process, environment read or second clock at the provider boundary.
fn utc_day(days: i64) -> String {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}")
}

pub(super) fn granted_docs(c: &CodemodePortConfig) -> Vec<ToolDoc> {
    let Some(d) = &c.domain else { return vec![] };
    let names = d.names(c.policy.role);
    d.docs(c.policy.role)
        .into_iter()
        .filter(|doc| names.contains(&doc.name) && !doc.is_mcp)
        .collect()
}

pub(super) fn view(c: &CodemodePortConfig) -> Option<TurnView> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let day = utc_day(i64::try_from(secs / 86400).ok()?);
    let effective = c.effective_policy();
    let (registry, dirs) = c.model_source(&effective);
    let tools = registry.model_catalog_view(effective.role, &granted_docs(c));
    if tools.len() > 256
        || tools
            .iter()
            .any(|(k, v)| k.len() > 64 || v.len() > 16 * 1024)
    {
        return None; // malformed grant, never silently render a partial authority
    }
    let environment = dirs.as_ref().map(render_dirs);
    let receipt = ViewReceipt {
        day,
        environment: environment.as_deref().map(hash),
        tools: tools.iter().map(|(k, v)| (k.clone(), hash(v))).collect(),
    };
    Some(TurnView {
        receipt,
        environment,
        tools,
    })
}

pub(crate) fn bash_environment(policy: &super::PathPolicy) -> String {
    render_dirs(&policy.bash_workdirs())
}

// This is the sandbox launcher, not the user's SHELL or client platform.
const COMMAND_SHELL: &str = "sh";

fn render_dirs(dirs: &super::super::paths::BashWorkdirs) -> String {
    let platform = match std::env::consts::OS {
        "linux" => "Linux",
        other => other,
    };
    let mut out =
        format!("<env>\nExecution platform: {platform}\nCommand shell: {COMMAND_SHELL}\n");
    if let Some(default) = &dirs.default_cwd {
        out.push_str(&format!("Default Bash working directory: {default}\nRelative cwd starts at that worktree root.\nExample: await bash({{ command: \"npm run test\" }})\n"));
    } else if let Some(first) = dirs.choices.first() {
        out.push_str("Bash working directories (choose the relevant one for each command):\n");
        for choice in dirs.choices.iter().take(24) {
            let label = serde_json::json!(choice.label)
                .to_string()
                .replace('<', "\\u003c")
                .replace('>', "\\u003e");
            out.push_str(&format!("- {} — {label}\n", choice.cwd));
        }
        if dirs.choices.len() > 24 {
            out.push_str("Additional directories omitted from this bounded preview.\n");
        }
        out.push_str(&format!(
            "Example: await bash({{ cwd: {}, command: \"npm run test\" }})\n",
            serde_json::json!(first.cwd)
        ));
    } else {
        out.push_str(
            "No Bash working directory is available for this grant. Do not run a command.\n",
        );
    }
    out.push_str("Virtual aliases belong in cwd only. Use relative paths inside command and pipe; pwd may report /workspace.\n</env>");
    out
}

#[derive(Clone)]
pub(super) struct CheckpointViewCache {
    path: std::path::PathBuf,
    plan: crate::plan::native::NativePlan,
}

fn checkpoint_key(cp: &crate::plan::native::Checkpoint) -> Option<String> {
    struct Sink(Sha256);
    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.update(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut out = Sink(Sha256::new());
    serde_json::to_writer(&mut out, cp).ok()?;
    Some(format!("{:x}", out.0.finalize()))
}

impl CheckpointViewCache {
    pub(super) fn prepare(
        c: &CodemodePortConfig,
        plan: &mut crate::plan::native::NativePlan,
    ) -> Self {
        use super::super::super::super::disk;
        let key = hash(&serde_json::json!([c.scope.key(), c.conversation_id]).to_string());
        let path = c
            .policy
            .host_data_dir
            .join("harnesses/model-view-receipts")
            .join(key);
        if let Some(cp) = &plan.previous
            && let Ok((saved, receipt, prefix)) =
                disk::read::<(String, ViewReceipt, Option<String>)>(&path, 128 * 1024)
            && checkpoint_key(cp).as_ref() == Some(&saved)
        {
            plan.prior_view = Some(receipt);
            plan.prior_native_prefix = prefix;
        }
        Self {
            path,
            plan: plan.clone(),
        }
    }

    pub(super) fn accepted(self) {
        use super::super::super::super::disk;
        if let Some(cp) = self.plan.completed.get()
            && let Some(view) = self.plan.offered_view.get()
            && let Some(key) = checkpoint_key(cp)
        {
            let _ = disk::json(
                &self.path,
                &(key, &view.receipt, self.plan.native_prefix.get()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workdir_examples_select_the_granted_checkout_not_a_relative_guess() {
        use super::super::super::{
            paths::{PathPolicy, ProjectMount},
            roles::CodemodeRole,
        };
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let host = root.join("host");
        fs::create_dir(&host).unwrap();
        let mut policy = PathPolicy {
            role: CodemodeRole::LeaderBuild,
            host_data_dir: host,
            home_dir: None,
            projects: vec![],
            other_registered_project_roots: vec![],
            allowed_external_roots: None,
        };
        for (id, marker) in [("repo-a", "first"), ("repo-b", "second")] {
            let dir = root.join(id);
            fs::create_dir(&dir).unwrap();
            assert!(
                std::process::Command::new("git")
                    .args(["init", "-q"])
                    .current_dir(&dir)
                    .status()
                    .unwrap()
                    .success()
            );
            fs::create_dir(dir.join("shared")).unwrap();
            fs::write(dir.join("shared/marker"), marker).unwrap();
            policy.projects.push(ProjectMount {
                project_id: id.into(),
                name: "Duplicate".into(),
                worktree_root: dir,
                pinned_commit: None,
            });
            let text = bash_environment(&policy);
            assert!(!text.contains(root.to_str().unwrap()));
            if policy.projects.len() == 1 {
                assert!(text.contains(r#"await bash({ command: "npm run test" })"#));
            } else {
                let dirs = policy.bash_workdirs();
                assert!(dirs.default_cwd.is_none());
                assert_eq!(dirs.choices.len(), 2);
                assert!(text.contains(&format!("cwd: {}", serde_json::json!(dirs.choices[0].cwd))));
                let mut evidence = Vec::new();
                for choice in &dirs.choices {
                    assert!(text.contains(&choice.cwd));
                    let cwd = format!("{}/shared", choice.cwd);
                    let (_, resolved) = policy.resolve_bash_cwd(Some(&cwd)).unwrap();
                    evidence.push(fs::read_to_string(resolved.join("marker")).unwrap());
                }
                evidence.sort();
                assert_eq!(evidence, vec!["first", "second"]);
                assert!(text.contains("inside command and pipe"));
            }
        }
    }

    #[test]
    fn prompt_shell_agrees_with_the_sandbox_launcher() {
        let runner = include_str!("../workspace/bash.rs");
        assert!(runner.contains(&format!(r#"tool(&bins, "{COMMAND_SHELL}")"#)));
    }

    #[test]
    fn utc_dates_survive_midnight_leap_and_century() {
        assert_eq!(utc_day(0), "1970-01-01");
        assert_eq!(utc_day(11016), "2000-02-29");
        assert_eq!(utc_day(11017), "2000-03-01");
        assert_eq!(utc_day(47541), "2100-03-01");
    }
}
