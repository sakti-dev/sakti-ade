use std::{fs, path::Path};

use sakti_protocol::InstallSkill;

use super::{Error, installer, store};

fn key(source: &str, slug: &str) -> Result<installer::SkillKey, Error> {
    installer::SkillKey::parse(&InstallSkill {
        source: source.into(),
        slug: slug.into(),
    })
}

fn fixture(root: &Path, directory: &str, name: &str) {
    let path = root.join("skills").join(directory);
    fs::create_dir_all(path.join("references")).unwrap();
    fs::write(
        path.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: A fixture skill\n---\n# Fixture\n"),
    )
    .unwrap();
    fs::write(path.join("references/usage.md"), "Usage notes").unwrap();
}

#[test]
fn accepts_only_repository_identifiers_and_path_safe_slugs() {
    assert_eq!(
        key("Owner/Repo", "some-skill").unwrap().source,
        "owner/repo"
    );
    for source in [
        "https://github.com/a/b",
        "a/b/c",
        "a/..",
        "a/b?ref",
        "a/.git",
    ] {
        assert!(matches!(key(source, "skill"), Err(Error::InvalidRequest)));
    }
    assert!(matches!(key("a/b", "../skill"), Err(Error::InvalidRequest)));
}

#[tokio::test]
async fn installs_one_complete_skill_and_persists_enablement() {
    let root = tempfile::tempdir().unwrap();
    let checkout = tempfile::tempdir().unwrap();
    fixture(checkout.path(), "selected", "selected");
    fixture(checkout.path(), "other", "other");
    let mut db = crate::db::connect_sqlite(
        &root.path().join("host.sqlite3"),
        crate::db::Policy::ServiceStartup,
    )
    .await
    .unwrap();
    reylo::sqlx::raw_sql(include_str!(
        "../../tests/fixtures/schema/managed-skills.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    drop(db);

    let key = key("Owner/Repo", "selected").unwrap();
    let stage = installer::staging(root.path()).unwrap();
    let (files, title) = installer::copy_selected(&stage, checkout.path(), &key)
        .await
        .unwrap();
    assert!(matches!(
        store::publish(
            root.path(),
            key.clone(),
            title.clone(),
            &stage.path().join("missing")
        )
        .await,
        Err(Error::Unavailable)
    ));
    assert!(store::find(root.path(), &key).await.unwrap().is_none());

    let installed = store::publish(root.path(), key.clone(), title, &files)
        .await
        .unwrap();
    drop(stage);

    let directory = root.path().join("skills").join(&installed.id);
    assert!(directory.join("SKILL.md").is_file());
    assert_eq!(
        fs::read_to_string(directory.join("references/usage.md")).unwrap(),
        "Usage notes"
    );
    assert_eq!(fs::read_dir(root.path().join("skills")).unwrap().count(), 1);
    assert_eq!(
        store::list(root.path()).await.unwrap(),
        vec![installed.clone()]
    );
    assert!(!installed.enabled);
    let id = uuid::Uuid::parse_str(&installed.id).unwrap();
    assert!(
        store::set_enabled(root.path(), id, true)
            .await
            .unwrap()
            .enabled
    );
    assert!(
        store::find(root.path(), &key)
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
    assert!(
        !store::set_enabled(root.path(), id, false)
            .await
            .unwrap()
            .enabled
    );
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_links_in_the_selected_skill_before_copying() {
    let root = tempfile::tempdir().unwrap();
    let checkout = tempfile::tempdir().unwrap();
    fixture(checkout.path(), "selected", "selected");
    let outside = root.path().join("sentinel");
    fs::write(&outside, "outside the skill").unwrap();
    std::os::unix::fs::symlink(&outside, checkout.path().join("skills/selected/link")).unwrap();

    let stage = installer::staging(root.path()).unwrap();
    let result =
        installer::copy_selected(&stage, checkout.path(), &key("a/b", "selected").unwrap()).await;
    assert!(matches!(result, Err(Error::UnsafeFiles)));
    assert!(!stage.path().join("content").exists());
}
