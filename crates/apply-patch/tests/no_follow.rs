use std::{fs, os::unix::fs::symlink};

use sakti_apply_patch::{LocalFs, apply_patch};

#[test]
fn no_follow_rejects_leaf_and_ancestor_links_for_every_patch_operation() {
    for path in ["link.txt", "linked/victim.txt"] {
        for body in [
            format!("*** Add File: {path}\n+changed"),
            format!("*** Update File: {path}\n@@\n-original\n+changed"),
            format!("*** Delete File: {path}"),
            format!("*** Update File: {path}\n*** Move to: moved.txt\n@@\n-original\n+changed"),
            format!("*** Update File: source.txt\n*** Move to: {path}\n@@\n-original\n+changed"),
            "*** Add File: linked/new/nested.txt\n+changed".to_string(),
            "*** Update File: source.txt\n*** Move to: linked/new/nested.txt\n@@\n-original\n+changed".to_string(),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let work = root.join("work");
            let outside = root.join("outside");
            fs::create_dir(&work).unwrap();
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("victim.txt"), "original\n").unwrap();
            fs::write(work.join("source.txt"), "original\n").unwrap();
            symlink(outside.join("victim.txt"), work.join("link.txt")).unwrap();
            symlink(&outside, work.join("linked")).unwrap();

            let patch = format!("*** Begin Patch\n{body}\n*** End Patch");
            let local_fs = LocalFs::new(&work, false);
            apply_patch(&patch, &local_fs).expect_err(&body);

            assert_eq!(
                fs::read_to_string(outside.join("victim.txt")).unwrap(),
                "original\n"
            );
            assert_eq!(
                fs::read_to_string(work.join("source.txt")).unwrap(),
                "original\n"
            );
            assert!(!outside.join("new").exists(), "{body}");
            assert!(!work.join("moved.txt").exists(), "{body}");
            assert!(
                fs::symlink_metadata(work.join("link.txt"))
                    .unwrap()
                    .is_symlink()
            );
        }
    }
}

#[test]
fn no_follow_applies_regular_files_and_follow_mode_follows_links() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let patch = "*** Begin Patch\n*** Add File: new/file.txt\n+original\n*** Update File: new/file.txt\n*** Move to: moved/file.txt\n@@\n-original\n+changed\n*** Add File: remove.txt\n+remove\n*** Delete File: remove.txt\n*** End Patch";
    apply_patch(patch, &LocalFs::new(&root, false)).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("moved/file.txt")).unwrap(),
        "changed\n"
    );
    assert!(!root.join("new/file.txt").exists());
    assert!(!root.join("remove.txt").exists());

    symlink(root.join("moved/file.txt"), root.join("link.txt")).unwrap();
    apply_patch(
        "*** Begin Patch\n*** Update File: link.txt\n@@\n-changed\n+followed\n*** End Patch",
        &LocalFs::new(&root, true),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(root.join("moved/file.txt")).unwrap(),
        "followed\n"
    );
}
