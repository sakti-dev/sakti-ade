//! Pure boundary checks plus actual controlled peer runs for each pinned dialect.
use super::{archive, disk, launch, registry, session, turn};
use sakti_runtime_contract::{DispatchState, RunErrorCode as E};
use serde_json::json;
use std::{
    fs,
    io::Cursor,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

struct Root(PathBuf);
impl Root {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("sakti-adapter-unit-{}", Uuid::new_v4()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn peer(&self, dir: &str) -> PathBuf {
        let path = self.0.join(dir);
        disk::directory(&path).unwrap();
        let f = path.join("peer");
        fs::write(&f, include_bytes!("peer.py")).unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o700)).unwrap();
        f
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn tar_entry(kind: tar::EntryType) -> Vec<u8> {
    let mut data = Vec::new();
    {
        let gz = flate2::write::GzEncoder::new(&mut data, flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(kind);
        h.set_size(0);
        h.set_mode(0o700);
        h.set_path("tool").unwrap();
        if kind.is_hard_link() || kind.is_symlink() {
            h.set_link_name("target").unwrap();
        }
        h.set_cksum();
        tar.append(&h, Cursor::new(Vec::<u8>::new())).unwrap();
        tar.into_inner().unwrap().finish().unwrap();
    }
    data
}
#[test]
fn distribution_archive_cannot_materialize_links_devices_or_reuse_an_existing_file() {
    use sakti_protocol::AgentInstallError as I;
    let root = Root::new();
    for kind in [
        tar::EntryType::Symlink,
        tar::EntryType::Link,
        tar::EntryType::Char,
        tar::EntryType::Fifo,
    ] {
        assert_eq!(
            archive::extract(&tar_entry(kind), "x.tar.gz", &root.0),
            Err(I::UnsafeArchive)
        );
        assert!(!root.0.join("tool").exists());
    }
    let bytes = tar_entry(tar::EntryType::Regular);
    assert!(archive::extract(&bytes, "x.tar.gz", &root.0).is_ok());
    assert_eq!(
        archive::extract(&bytes, "x.tar.gz", &root.0),
        Err(I::UnsafeArchive)
    );
}
#[test]
fn pins_and_policy_do_not_infer_readiness_from_provider_identity() {
    assert_eq!(registry::records().len(), 4);
    assert!(registry::get("claude-code").is_none());
    for (id, bridge, version) in [
        ("codex", "codex-acp", "2.14.0"),
        ("pi", "pi-acp", "0.0.36"),
        ("mistral-vibe", "mistral-vibe", "3.2.1"),
        ("antigravity", "antigravity-acp", "1.5.29"),
    ] {
        let r = registry::get(id).unwrap();
        assert_eq!(r.id, bridge);
        assert_eq!(r.version, version);
        assert!(!super::providers::enforces_no_tools(
            super::providers::Profile::Unverified,
            id,
            Some("@mistralai/mistral-vibe"),
            Some(version),
            Path::new("/nonexistent")
        ));
    }
    if cfg!(target_os = "linux") && cfg!(target_arch = "x86_64") {
        assert_eq!(
            registry::get("antigravity").unwrap().binary().unwrap().args,
            ["acp", "--process-per-session"]
        );
    }
}
#[tokio::test]
async fn controlled_dialects_apply_config_auth_and_emit_only_assistant_text() {
    let root = Root::new();
    for rec in registry::records() {
        let peer = root.peer(rec.key());
        let folder = peer.parent().unwrap();
        let cfg = sakti_protocol::AgentConfiguration {
            agent_id: rec.key().into(),
            model: Some("b".into()),
            options: [("reasoning_effort".into(), "high".into())]
                .into_iter()
                .collect(),
        };
        let (tx, mut rx) = mpsc::channel(2);
        let input = turn::Input {
            capture: None,
            config: &cfg,
            role: None,
            prompt: json!([{"type":"text","text":"hello"}]),
            tx: &tx,
        };
        let (_stop, s) = watch::channel(false);
        for mode in ["config", "auth", "ignore"] {
            fs::write(folder.join("mode"), mode).unwrap();
            let res = session::exchange(
                &root.0,
                &root.0,
                rec,
                &peer,
                Some(&input),
                s.clone(),
                s.clone(),
            )
            .await;
            match mode {
                "config" => {
                    assert!(res.is_ok(), "{mode} {}", rec.key());
                    assert_eq!(
                        rx.recv().await,
                        Some(sakti_runtime_contract::RunEvent::TextDelta("hello".into()))
                    );
                }
                "auth" => {
                    let e = res.err().unwrap();
                    assert_eq!(
                        (e.code, e.dispatch),
                        (E::AuthRequired, DispatchState::NotDispatched)
                    );
                }
                _ => {
                    let e = res.err().unwrap();
                    assert_eq!(
                        (e.code, e.dispatch),
                        (E::UnsupportedConfiguration, DispatchState::NotDispatched)
                    );
                }
            }
        }
        let calls = fs::read_to_string(folder.join("calls")).unwrap();
        assert_eq!(calls.lines().filter(|a| *a == "session/prompt").count(), 1);
    }
}
#[test]
fn antigravity_uses_manifest_args_and_scrubs_user_keyring_overrides() {
    let root = Root::new();
    let rec = registry::get("antigravity").unwrap();
    let (c, _) = launch::command(&root.0, &root.0, rec, &root.peer("antigravity")).unwrap();
    let c = c.as_std();
    assert_eq!(
        c.get_args()
            .map(|v| v.to_string_lossy())
            .collect::<Vec<_>>(),
        ["acp", "--process-per-session"]
    );
    assert!(
        c.get_envs()
            .any(|(k, v)| k == "AGY_CLI_DISABLE_AUTO_UPDATE" && v.is_some_and(|s| s == "true"))
    );
}

#[tokio::test]
async fn offline_binary_install_is_idempotent_and_bad_update_preserves_activation() {
    use sakti_protocol::{AgentInstallError as I, AgentInstallState as S, InstallAgentRequest};
    use std::collections::BTreeMap;
    let root = Root::new();
    let h = super::open(&root.0).unwrap();
    let bytes = include_bytes!("peer.py");
    let mut data = Vec::new();
    {
        let gz = flate2::write::GzEncoder::new(&mut data, flate2::Compression::fast());
        let mut builder = tar::Builder::new(gz);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o700);
        header.set_size(bytes.len() as u64);
        header.set_path("antigravity").unwrap();
        header.set_cksum();
        builder.append(&header, bytes.as_slice()).unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    let hash = archive::sha(&data);
    let cache = root.0.join("harnesses/antigravity/cache");
    disk::write(&cache.join(&hash), &data).unwrap();
    let fixture = |version: &str, checksum: String| {
        let mut bins = BTreeMap::new();
        bins.insert(
            format!("linux-{}", std::env::consts::ARCH),
            registry::Binary {
                archive: "https://invalid.invalid/private-fixture.tar.gz".into(),
                cmd: "./antigravity".into(),
                args: vec!["acp".into(), "--process-per-session".into()],
                sha256: checksum,
            },
        );
        &*Box::leak(Box::new(registry::Record {
            id: "antigravity-acp".into(),
            name: "Fixture".into(),
            version: version.into(),
            distribution: registry::Distribution {
                binary: Some(bins),
                npx: None,
            },
        }))
    };
    let pinned = fixture("1.5.29", hash);
    let req = InstallAgentRequest {
        request_id: Uuid::new_v4().to_string(),
        expected_version: pinned.version.clone(),
    };
    let accepted = h.install(pinned, req.clone()).await.unwrap();
    assert!(accepted.0);
    assert_eq!(accepted.1.state, S::Installing);
    let replay = h.install(pinned, req).await.unwrap();
    assert!(!replay.0);
    assert_eq!(replay.1.request_id, accepted.1.request_id);
    async fn settled(
        h: &super::Harnesses,
        r: &registry::Record,
    ) -> sakti_protocol::AgentInstallation {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let status = h.status(r).await.unwrap();
                if status.state != S::Installing {
                    return status;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    }
    let ok = settled(&h, pinned).await;
    assert_eq!(ok.state, S::Installed);
    assert_eq!(ok.active_version.as_deref(), Some("1.5.29"));
    let wrong = "f".repeat(64);
    disk::write(&cache.join(&wrong), b"changed archive").unwrap();
    let updated = fixture("1.6.0", wrong);
    h.install(
        updated,
        InstallAgentRequest {
            request_id: Uuid::new_v4().to_string(),
            expected_version: "1.6.0".into(),
        },
    )
    .await
    .unwrap();
    let fail = settled(&h, updated).await;
    assert_eq!(fail.error_code, Some(I::ChecksumMismatch));
    assert_eq!(fail.active_version.as_deref(), Some("1.5.29"));
    h.shutdown().await.unwrap();
}

#[test]
fn pi_wrapper_discards_injected_paths_and_enforces_the_exact_native_argv() {
    use std::process::Command;
    let r = Root::new();
    let wrapper = r.0.join("pi-rpc");
    let native = r.0.join("controlled native");
    fs::write(
        &wrapper,
        include_bytes!("../providers/pi/legacy-acp-rpc.sh"),
    )
    .unwrap();
    fs::write(&native, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$RECORD\"\n").unwrap();
    fs::set_permissions(&native, fs::Permissions::from_mode(0o700)).unwrap();
    let receipt = r.0.join("invoked");
    let record = r.0.join("argv");
    let run = |direct: bool, args: &[&str]| {
        let mut command = Command::new("/bin/sh");
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("SAKTI_PI_NODE", &native)
            .env("SAKTI_PI_ENTRY", "entry path")
            .env("SAKTI_PI_RECEIPT", &receipt)
            .env("RECORD", &record);
        if direct {
            command.env("SAKTI_PI_RPC_BIN", &native);
        }
        command.arg(&wrapper).args(args).status().unwrap().code()
    };
    assert_eq!(
        run(
            false,
            &[
                "--mode",
                "rpc",
                "--no-themes",
                "--session",
                "--extension evil"
            ]
        ),
        Some(0)
    );
    assert_eq!(
        fs::read_to_string(&record)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "entry path",
            "--mode",
            "rpc",
            "--no-session",
            "--no-tools",
            "--no-extensions",
            "--no-skills",
            "--no-prompt-templates",
            "--no-themes",
            "--no-context-files",
            "--no-approve",
            "--offline"
        ]
    );
    fs::remove_file(&receipt).unwrap();
    assert_eq!(
        run(false, &["--extension", "/some/extension", "--no-themes"]),
        Some(64)
    );
    assert!(!receipt.exists());
    let legacy = fs::read_to_string(&record).unwrap();
    assert_eq!(run(true, &["--mode", "rpc", "--no-themes"]), Some(0));
    assert_eq!(
        fs::read_to_string(&record).unwrap(),
        legacy.split_once('\n').unwrap().1
    );
}
