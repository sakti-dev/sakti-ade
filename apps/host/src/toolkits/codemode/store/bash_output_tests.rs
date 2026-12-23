use super::*;
use reylo::sqlx::Connection as _;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::symlink;

async fn db(root: &Path) -> SqliteConnection {
    super::super::super::connect_sqlite(
        &root.join("host.sqlite3"),
        super::super::super::Policy::ServiceStartup,
    )
    .await
    .unwrap()
}

async fn setup() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let mut c = db(root.path()).await;
    super::super::install_sqlx(&mut c).await.unwrap();
    fs::create_dir_all(root.path().join("checkout/src")).unwrap();
    root
}

fn owner(root: &Path, ordinal: u32) -> Owner {
    Owner {
        scope: Scope::Worker,
        conversation_id: "chat".into(),
        turn_id: "turn".into(),
        script_id: "script".into(),
        ordinal,
        project_id: "proj".into(),
        worktree_root: root.join("checkout"),
        cwd: root.join("checkout/src"),
    }
}

fn start(root: &Path, ordinal: u32) -> Writer {
    Writer::start(root, owner(root, ordinal), "printf logs").unwrap()
}

async fn read(root: &Path, id: &str) -> (Log, Vec<u8>) {
    let (log, mut file) = read_saved(root, Scope::Worker, "chat", id)
        .await
        .unwrap()
        .unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    (log, bytes)
}

async fn restart(c: &mut SqliteConnection, root: &Path) {
    let mut tx = c.begin_with("BEGIN IMMEDIATE").await.unwrap();
    recover(&mut tx, root).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn complete_file_reopens_scoped_and_keeps_legacy_namespace_separate() {
    let tmp = setup().await;
    let root = tmp.path();
    let mut w = start(root, 1);
    let id = w.id().to_owned();
    assert!(valid_id(&id));
    assert!(
        read_saved(root, Scope::Worker, "chat", &id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(Writer::start(root, owner(root, 1), "again").is_err());
    let body = b"prefix\xe2\x82\xac\x00\xff\n";
    for chunk in body.chunks(2) {
        w.append(chunk).unwrap();
    }
    let result = w.finish(Status::Completed, Some(17)).unwrap();
    assert_eq!(result.id, id);
    let mut c = db(root).await;
    super::super::install_sqlx(&mut c).await.unwrap();
    let (log, mut file) = read_saved(root, Scope::Worker, "chat", &id)
        .await
        .unwrap()
        .unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    drop(file);
    assert_eq!(bytes, body);
    let database = fs::read(root.join("host.sqlite3")).unwrap();
    assert!(!database.windows(body.len()).any(|w| w == body));
    assert_eq!(log.exit_code, Some(17));
    assert_eq!(log.status, Status::Completed);
    assert_eq!(log.owner.ordinal, 1);
    assert!(!log.truncated);
    for (scope, chat, candidate) in [
        (Scope::Worker, "other", id.as_str()),
        (Scope::Plan, "chat", id.as_str()),
        (Scope::Worker, "chat", "../unrelated"),
        (Scope::Worker, "chat", "old"),
    ] {
        assert!(
            read_saved(root, scope, chat, candidate)
                .await
                .unwrap()
                .is_none()
        );
    }
    assert!(
        super::super::read_overflow(root.to_owned(), id.clone(), 0, 128)
            .await
            .unwrap()
            .is_none()
    );
    // Even a deliberately colliding *string* cannot alias a different table or file suffix.
    let mut tx = c.begin().await.unwrap();
    let artifact = super::super::stage_overflow(
        &mut tx,
        root,
        super::super::OverflowOwner {
            scope: Scope::Worker,
            conversation_id: "chat",
            turn_id: "turn",
            script_id: "script",
        },
        &id,
        b"legacy".to_vec(),
        1,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    artifact.keep();
    assert_eq!(
        super::super::read_overflow(root.to_owned(), id.clone(), 0, 128)
            .await
            .unwrap()
            .unwrap()
            .content,
        "legacy"
    );
    assert_eq!(read(root, &id).await.1, body);
    let (_, mut fd) = read_saved(root, Scope::Worker, "chat", &id)
        .await
        .unwrap()
        .unwrap();
    assert!(fd.write_all(b"!").is_err());
    assert_eq!(fd.seek(SeekFrom::Start(0)).unwrap(), 0);
}

#[tokio::test]
async fn caps_preserve_original_exit_and_partial_terminal_status() {
    let tmp = setup().await;
    let root = tmp.path();
    for (i, status, exit) in [
        (1, Status::Completed, Some(31)),
        (2, Status::TimedOut, None),
        (3, Status::Interrupted, None),
    ] {
        let mut w = start(root, i);
        let chunk = [0x99; 8192];
        for _ in 0..(CAP / chunk.len() + 3) {
            w.append(&chunk).unwrap();
        }
        w.append(b"tail").unwrap();
        let id = w.finish(status, exit).unwrap().id;
        let (log, bytes) = read(root, &id).await;
        assert!(log.truncated);
        assert_eq!((log.status, log.exit_code), (status, exit));
        assert_eq!(bytes.len(), CAP);
        assert!(bytes.iter().all(|b| *b == 0x99));
    }
    let mut partial = start(root, 5);
    partial.append(b"head").unwrap();
    partial.mark_incomplete();
    partial.append(b"tail").unwrap();
    let id = partial.finish(Status::Completed, Some(19)).unwrap().id;
    let (log, bytes) = read(root, &id).await;
    assert_eq!(
        (log.status, log.exit_code, log.truncated),
        (Status::Completed, Some(19), true)
    );
    assert_eq!(bytes, b"headtail");

    let mut dropped = start(root, 4);
    let id = dropped.id().to_owned();
    dropped.append(b"before cancel").unwrap();
    drop(dropped);
    let (log, bytes) = read(root, &id).await;
    assert_eq!(
        (log.status, log.exit_code, log.truncated),
        (Status::Interrupted, None, true)
    );
    assert_eq!(bytes, b"before cancel");
}

#[test]
fn crash_child() {
    let Some(home) = std::env::var_os("SAKTI_TEST_BASH_SPOOL_CRASH_DIR") else {
        return;
    };
    let root = PathBuf::from(home);
    let mut writer = start(&root, 7);
    writer.append(b"durable prefix\xfe").unwrap();
    // No destructor/finish runs (an ordinary exit() is enough to discard the process).
    std::process::exit(73);
}

#[tokio::test]
async fn restart_recovers_abandoned_prefix_and_removes_only_its_own_orphans() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let database = root.join("host.sqlite3");
    fs::File::create_new(&database).unwrap();
    super::super::super::migrate::prepare(&database)
        .await
        .unwrap();
    fs::create_dir_all(root.join("checkout/src")).unwrap();
    let module = module_path!().split_once("::").unwrap().1;
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::crash_child")])
        .env("SAKTI_TEST_BASH_SPOOL_CRASH_DIR", root)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    let mut c = db(root).await;
    let id: String = sqlx::query_scalar(
        "SELECT id FROM codemode_bash_output WHERE ordinal=7 AND state='writing'",
    )
    .fetch_one(&mut c)
    .await
    .unwrap();
    assert!(
        read_saved(root, Scope::Worker, "chat", &id)
            .await
            .unwrap()
            .is_none()
    );
    let (dir, at) = artifact_dir(root, false).unwrap();
    let orphan = at.join(filename(&new_id()));
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&orphan)
        .unwrap();
    fs::write(at.join("legacy.txt"), b"safe").unwrap();
    let previous = start(root, 8).finish(Status::Completed, Some(0)).unwrap();
    let old_id = "run-37338170-f921-4ec0-bad6-ecdfbd74fed3";
    fs::rename(at.join(filename(&previous.id)), at.join(filename(old_id))).unwrap();
    sqlx::query("UPDATE codemode_bash_output SET id=?1 WHERE id=?2")
        .bind(old_id)
        .bind(&previous.id)
        .execute(&mut c)
        .await
        .unwrap();
    assert!(
        read_saved(root, Scope::Worker, "chat", old_id)
            .await
            .unwrap()
            .is_none()
    );
    restart(&mut c, root).await;
    restart(&mut c, root).await;
    let (log, bytes) = read(root, &id).await;
    assert_eq!(bytes, b"durable prefix\xfe");
    assert_eq!(
        (log.status, log.exit_code, log.truncated),
        (Status::Interrupted, None, true)
    );
    assert!(!orphan.exists());
    assert!(!at.join(filename(old_id)).exists());
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM codemode_bash_output WHERE ordinal=8")
            .fetch_one(&mut c)
            .await
            .unwrap();
    assert_eq!(remaining, 0);
    assert_eq!(fs::read(at.join("legacy.txt")).unwrap(), b"safe");
    let entries = fs::read_dir(&at).unwrap().count();
    restart(&mut c, root).await;
    let (log_again, bytes_again) = read(root, &id).await;
    assert_eq!(bytes_again, bytes);
    assert_eq!(
        (log_again.status, log_again.exit_code, log_again.truncated),
        (Status::Interrupted, None, true)
    );
    assert_eq!(fs::read_dir(&at).unwrap().count(), entries);
    drop(dir);
}

#[tokio::test]
async fn incompatible_bash_output_schema_is_rejected() {
    let root = tempfile::tempdir().unwrap();
    let mut c = db(root.path()).await;
    sqlx::raw_sql(
        "CREATE TABLE codemode_bash_output (
            id TEXT PRIMARY KEY,
            scope TEXT NOT NULL,
            conversation_id TEXT NOT NULL,
            turn_id TEXT NOT NULL,
            script_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            project_id TEXT NOT NULL,
            root_path BLOB NOT NULL,
            cwd_path BLOB NOT NULL,
            root_identity BLOB NOT NULL,
            cwd_identity BLOB NOT NULL,
            file_identity BLOB NOT NULL,
            command TEXT NOT NULL,
            state TEXT NOT NULL,
            exit_code INTEGER,
            total_bytes INTEGER NOT NULL DEFAULT 0,
            truncated INTEGER NOT NULL DEFAULT 0,
            started_ms INTEGER NOT NULL,
            ended_ms INTEGER
        ) STRICT",
    )
    .execute(&mut c)
    .await
    .unwrap();
    let error = super::super::install_sqlx(&mut c).await.unwrap_err();
    assert!(matches!(error, sqlx::Error::Protocol(message)
            if message == "Incompatible codemode_bash_output schema"));
}

#[tokio::test]
async fn retention_skips_active_readers_writers_and_rejects_saturation() {
    let tmp = setup().await;
    let root = tmp.path();
    let mut first = start(root, 1);
    first.append(b"reader").unwrap();
    let first = first.finish(Status::Completed, Some(0)).unwrap().id;
    let (_, mut lease) = read_saved(root, Scope::Worker, "chat", &first)
        .await
        .unwrap()
        .unwrap();
    let writers: Vec<_> = (2..=SLOTS as u32).map(|i| start(root, i)).collect();
    let mut c = db(root).await;
    // A repeated install never steals a live writer, even in the same process.
    super::super::install_sqlx(&mut c).await.unwrap();
    assert!(Writer::start(root, owner(root, 99), "busy").is_err());
    assert_eq!(
        fs::read_dir(root.join("codemode-artifacts"))
            .unwrap()
            .count(),
        SLOTS
    );
    assert!(
        read_saved(root, Scope::Worker, "chat", writers[0].id())
            .await
            .unwrap()
            .is_none()
    );
    let mut bytes = Vec::new();
    lease.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"reader");
    // Release LOCK_SH explicitly so a concurrent fork()/pre_exec cannot keep it pinned.
    let _ = unlock(&lease);
    drop(lease);
    let last = start(root, 99);
    assert!(
        read_saved(root, Scope::Worker, "chat", &first)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        fs::read_dir(root.join("codemode-artifacts"))
            .unwrap()
            .count(),
        SLOTS
    );
    assert!(
        read_saved(root, Scope::Worker, "chat", last.id())
            .await
            .unwrap()
            .is_none()
    );
    drop(writers);
}

#[tokio::test]
async fn private_file_and_worktree_identity_are_not_replaceable_by_path() {
    let tmp = setup().await;
    let root = tmp.path();
    let expected = owner(root, 1);
    let rootfd = File::open(&expected.worktree_root).unwrap();
    let cwdfd = File::open(&expected.cwd).unwrap();
    let w = start(root, 1);
    assert!(w.matches_dirs(&rootfd, &cwdfd));
    let log = w.finish(Status::Completed, Some(0)).unwrap();
    fs::rename(&expected.cwd, root.join("old-cwd")).unwrap();
    fs::create_dir(&expected.cwd).unwrap();
    assert!(!log.matches_dirs(&rootfd, &File::open(&expected.cwd).unwrap()));
    assert!(
        read_saved(root, Scope::Worker, "chat", &log.id)
            .await
            .unwrap()
            .is_none()
    );
    fs::remove_dir(&expected.cwd).unwrap();
    fs::rename(root.join("old-cwd"), &expected.cwd).unwrap();
    assert!(
        read_saved(root, Scope::Worker, "chat", &log.id)
            .await
            .unwrap()
            .is_some()
    );
    let path = root.join("codemode-artifacts").join(filename(&log.id));
    let original = root.join("original");
    fs::rename(&path, &original).unwrap();
    symlink(&original, &path).unwrap();
    assert!(
        read_saved(root, Scope::Worker, "chat", &log.id)
            .await
            .is_err()
    );
    fs::remove_file(&path).unwrap();
    fs::hard_link(&original, &path).unwrap();
    assert!(
        read_saved(root, Scope::Worker, "chat", &log.id)
            .await
            .is_err()
    );
    fs::remove_file(&path).unwrap();
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    assert!(
        read_saved(root, Scope::Worker, "chat", &log.id)
            .await
            .unwrap()
            .is_none()
    );
    let mut overlap = owner(root, 2);
    overlap.worktree_root = root.to_owned();
    assert!(Writer::start(root, overlap, "unsafe").is_err());
}
