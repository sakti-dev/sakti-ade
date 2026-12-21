use super::*;
use std::os::unix::fs::symlink;

fn policy(root: &Path) -> PathPolicy {
    PathPolicy {
        role: CodemodeRole::LeaderBuild,
        host_data_dir: root.join("private-data"),
        home_dir: None,
        projects: Vec::new(),
        other_registered_project_roots: Vec::new(),
        allowed_external_roots: None,
    }
}

fn mount(root: &Path, dir: &str, sentinel: &str) -> ProjectMount {
    let root = root.join(dir);
    fs::create_dir_all(root.join("apps/client")).unwrap();
    // Local fixture setup only; cwd resolution itself never invokes Git.
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "--template="])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    fs::write(root.join("sentinel"), format!("{sentinel}-root")).unwrap();
    fs::write(root.join("apps/client/sentinel"), sentinel).unwrap();
    ProjectMount {
        project_id: "same-project".into(),
        name: "Desktop".into(),
        worktree_root: root,
        pinned_commit: None,
    }
}

// Probe only once resolution has succeeded. The counter is private to the fixture;
// neither a printed cwd nor the fact that the two checkout layouts match is proof.
#[derive(Default)]
struct Probe(BTreeMap<String, usize>);

impl Probe {
    fn visit(&mut self, policy: &PathPolicy, cwd: Option<&str>) -> Result<String, PathError> {
        let (_, dir) = policy.resolve_bash_cwd(cwd)?;
        let contents = fs::read_to_string(dir.join("sentinel")).expect("exact sentinel");
        *self.0.entry(contents.clone()).or_default() += 1;
        Ok(contents)
    }
}

fn only_alias(policy: &PathPolicy) -> String {
    let view = policy.bash_workdirs();
    assert_eq!(view.choices.len(), 1);
    let cwd = view.default_cwd.expect("single valid default");
    assert_eq!(view.choices[0].cwd, cwd);
    cwd
}

fn rejected(policy: &PathPolicy, cwd: Option<&str>) -> serde_json::Value {
    let error = match policy.resolve_bash_cwd(cwd) {
        Err(error) => error,
        Ok(_) => panic!("unexpected Bash cwd acceptance"),
    };
    let body = super::super::ToolError::from(error).0;
    assert_eq!(body["code"], "bash_cwd");
    body
}

#[test]
fn single_default_relative_explicit_and_usable_recovery() {
    let store = tempfile::tempdir().unwrap();
    let mut p = policy(store.path());
    p.projects.push(mount(store.path(), "private-a", "A"));
    let cwd = only_alias(&p);
    let mut probe = Probe::default();
    assert_eq!(probe.visit(&p, None).unwrap(), "A-root");
    assert_eq!(probe.visit(&p, Some("apps/client")).unwrap(), "A");
    assert_eq!(
        probe
            .visit(&p, Some(&format!("{cwd}/apps/client")))
            .unwrap(),
        "A"
    );
    assert_eq!(probe.0["A"], 2);
    assert_eq!(probe.0["A-root"], 1);
    let body = rejected(&p, Some("does-not-exist"));
    assert_eq!(body["choices"][0]["cwd"], cwd);
    assert_eq!(body["retry"], r#"await bash({ command: "npm run test" })"#);
}

#[test]
fn takeover_reorder_revocation_and_replacement_do_not_rebind() {
    let store = tempfile::tempdir().unwrap();
    let mut p = policy(store.path());
    let a = mount(store.path(), "private-a", "A");
    let mut b = mount(store.path(), "private-b", "B");
    p.projects.push(a.clone());
    let cwd_a = only_alias(&p);
    p.projects = vec![b.clone()];
    let cwd_b = only_alias(&p);
    assert_ne!(cwd_a, cwd_b);
    let pin_b = File::open(&b.worktree_root).unwrap();
    assert!(b.matches_bash_cwd_pin(&cwd_b, &pin_b));
    assert!(!a.matches_bash_cwd_pin(&cwd_a, &pin_b));
    p.projects.insert(0, a.clone());
    let both = p.bash_workdirs();
    assert_eq!(both.choices.len(), 2);
    assert!(both.default_cwd.is_none());
    assert!(matches!(
        p.project(Some("Desktop")),
        Err(PathError::AmbiguousProject { .. })
    ));
    p.projects.reverse();
    assert_eq!(both, p.bash_workdirs());

    let mut probe = Probe::default();
    assert_eq!(
        probe
            .visit(&p, Some(&format!("{cwd_a}/apps/client")))
            .unwrap(),
        "A"
    );
    assert_eq!(
        probe
            .visit(&p, Some(&format!("{cwd_b}/apps/client")))
            .unwrap(),
        "B"
    );
    for invalid in [None, Some("apps/client"), Some("/workspace/desktop")] {
        assert!(probe.visit(&p, invalid).is_err());
        let error = rejected(&p, invalid);
        assert_eq!(
            error["choices"],
            serde_json::to_value(&both.choices).unwrap()
        );
        assert!(
            error["retry"]
                .as_str()
                .unwrap()
                .contains(both.choices[0].cwd.as_str())
        );
        assert!(error["message"].as_str().unwrap().contains("not a default"));
    }
    let physical = b.worktree_root.to_str().unwrap();
    let error = rejected(&p, Some(physical));
    assert_eq!(
        error["retry"],
        format!(r#"await bash({{ cwd: "{cwd_b}", command: "npm run test" }})"#)
    );
    assert!(!error.to_string().contains(physical));

    p.projects = vec![b.clone()];
    assert_eq!(only_alias(&p), cwd_b);
    assert!(probe.visit(&p, Some(&cwd_a)).is_err());
    // Replacing the physical checkout at the *same* path with the same Project
    // and name must also make its old alias invalid.
    fs::rename(&b.worktree_root, store.path().join("retired")).unwrap();
    b = mount(store.path(), "private-b", "B2");
    p.projects = vec![b];
    let cwd_b2 = only_alias(&p);
    assert_ne!(cwd_b, cwd_b2);
    let replacement = File::open(&p.projects[0].worktree_root).unwrap();
    assert!(!p.projects[0].matches_bash_cwd_pin(&cwd_b, &replacement));
    assert!(!p.projects[0].matches_bash_cwd_pin(&cwd_b2, &pin_b));
    assert!(probe.visit(&p, Some(&cwd_b)).is_err());
    assert!(
        !rejected(&p, Some(&cwd_b))
            .to_string()
            .contains(cwd_b.as_str())
    );
    assert_eq!(
        probe
            .visit(&p, Some(&format!("{cwd_b2}/apps/client")))
            .unwrap(),
        "B2"
    );
    assert_eq!(
        probe.0,
        BTreeMap::from([("A".into(), 1), ("B".into(), 1), ("B2".into(), 1)])
    );
}

#[test]
fn no_escape_no_fallback_no_role_escalation() {
    let store = tempfile::tempdir().unwrap();
    let mut p = policy(store.path());
    let error = rejected(&p, None);
    assert_eq!(error["choices"], serde_json::json!([]));
    assert!(error.get("retry").is_none());

    let mut a = mount(store.path(), "secret-host-path", "A");
    a.name = a.worktree_root.to_string_lossy().into_owned();
    let b = mount(store.path(), "secret-elsewhere", "B");
    symlink(a.worktree_root.join("apps"), a.worktree_root.join("inside")).unwrap();
    symlink(&b.worktree_root, a.worktree_root.join("outside")).unwrap();
    p.projects.push(a.clone());
    let cwd = only_alias(&p);
    assert_eq!(p.bash_workdirs().choices[0].label, "Worktree");
    for invalid in [
        "",
        "..",
        "apps/../apps",
        ".git",
        "/workspace",
        "//workspace/test",
        "outside",
        "inside",
        "sentinel",
        "apps/bad\0name",
        &format!("{cwd}x"),
        &format!("{cwd}//apps"),
        &format!("{cwd}/../apps"),
        &format!("{cwd}/outside"),
        a.worktree_root.to_str().unwrap(),
    ] {
        let error = rejected(&p, Some(invalid)).to_string();
        assert!(!error.contains("secret-host-path"));
        assert!(!error.contains("secret-elsewhere"));
    }
    a.name = "東京 ".repeat(100);
    p.projects[0] = a.clone();
    assert_eq!(only_alias(&p), cwd); // label is not the alias identity
    assert!(p.bash_workdirs().choices[0].label.len() <= 64);

    // A root symlink cannot become a mount. A missing/unsafe candidate must
    // not silently redirect an ambiguous relative cwd to the remaining mount.
    symlink(&b.worktree_root, store.path().join("link")).unwrap();
    let mut bad = b;
    bad.worktree_root = store.path().join("link");
    p.projects.push(bad);
    let available = p.bash_workdirs();
    assert_eq!(available.choices.len(), 1);
    assert!(available.default_cwd.is_none());
    rejected(&p, None);
    p.projects.truncate(1);
    p.projects[0].pinned_commit = Some("a".repeat(40));
    assert!(p.bash_workdirs().choices.is_empty());
    rejected(&p, Some(&cwd));
    p.projects = vec![a];
    p.role = CodemodeRole::Verify;
    assert!(p.bash_workdirs().choices.is_empty());
    assert!(rejected(&p, Some(&cwd)).get("retry").is_none());
}
