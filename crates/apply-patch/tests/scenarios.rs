use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use sakti_apply_patch::{LocalFs, apply_patch};
use tempfile::tempdir;

#[test]
fn test_apply_patch_scenarios() {
    let scenarios_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scenarios");
    let mut entries: Vec<PathBuf> = fs::read_dir(&scenarios_dir)
        .expect("read scenarios dir")
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.is_dir())
        .collect();
    entries.sort();
    assert!(
        entries.len() >= 24,
        "expected at least 24 scenario fixtures, found {}",
        entries.len()
    );
    for path in entries {
        run_apply_patch_scenario(&path);
    }
}

fn run_apply_patch_scenario(dir: &Path) {
    let tmp = tempdir().expect("tempdir");
    let input_dir = dir.join("input");
    if input_dir.is_dir() {
        copy_dir_recursive(&input_dir, tmp.path());
    }

    let patch = fs::read_to_string(dir.join("patch.txt")).expect("read patch.txt");
    let local_fs = LocalFs::new(tmp.path(), true);
    // Intentionally ignore Err because negative scenarios specify expected unchanged state.
    let _ = apply_patch(&patch, &local_fs);

    let expected_snapshot = snapshot_dir(&dir.join("expected"));
    let actual_snapshot = snapshot_dir(tmp.path());
    assert_eq!(
        actual_snapshot,
        expected_snapshot,
        "Scenario {} did not match expected final state",
        dir.display()
    );
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    File(Vec<u8>),
    Dir,
}

fn snapshot_dir(root: &Path) -> BTreeMap<PathBuf, Entry> {
    let mut entries = BTreeMap::new();
    if root.is_dir() {
        snapshot_dir_recursive(root, root, &mut entries);
    }
    entries
}

fn snapshot_dir_recursive(base: &Path, dir: &Path, entries: &mut BTreeMap<PathBuf, Entry>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let entry = entry.expect("entry");
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(base) else {
            continue;
        };
        let rel = rel.to_path_buf();
        let metadata = fs::metadata(&path).expect("metadata");
        if metadata.is_dir() {
            entries.insert(rel, Entry::Dir);
            snapshot_dir_recursive(base, &path, entries);
        } else if metadata.is_file() {
            entries.insert(rel, Entry::File(fs::read(&path).expect("read file")));
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).expect("read_dir") {
        let entry = entry.expect("entry");
        let path = entry.path();
        let dest_path = dst.join(entry.file_name());
        let metadata = fs::metadata(&path).expect("metadata");
        if metadata.is_dir() {
            fs::create_dir_all(&dest_path).expect("create_dir_all");
            copy_dir_recursive(&path, &dest_path);
        } else if metadata.is_file() {
            if let Some(parent) = dest_path.parent() {
                fs::create_dir_all(parent).expect("create_dir_all");
            }
            fs::write(&dest_path, fs::read(&path).expect("read")).expect("write");
        }
    }
}
