//! Exercise the real shared launcher using a private, synthetic distribution.
//! Only the executable, credentials, provider dialect and manager are fakes.
use super::*;
use harnesses::{
    process::scopes::{self, Live, Manager, Receipt},
    worker_rpc::{self, NativeSpec, Spec},
};
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    sync::Mutex,
};
use worker_runtime_contract::Enforcement;

struct ManagerStub {
    available: bool,
    live: Mutex<Option<(u32, Live)>>,
}

impl Manager for ManagerStub {
    fn available(&self) -> bool {
        self.available
    }

    fn start(&self, r: &Receipt, pid: u32) -> io::Result<()> {
        *self.live.lock().unwrap() = Some((
            pid,
            Live {
                invocation: uuid::Uuid::new_v4().simple().to_string(),
                group: format!("/user.slice/{}/{}", r.slice(), r.unit),
                populated: true,
            },
        ));
        Ok(())
    }

    fn inspect(&self, r: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>> {
        Ok(self.live.lock().unwrap().as_ref().map(|(owner, live)| {
            assert!(pid.is_none_or(|p| p == *owner));
            assert!(live.group.ends_with(&r.unit));
            live.clone()
        }))
    }

    fn kill(&self, _: &Receipt) -> io::Result<()> {
        self.live.lock().unwrap().take();
        Ok(())
    }
}

const BASE: Spec = Spec {
    id: "antigravity",
    version: "1.5.29",
    option: "thought_level",
    enforcement: Enforcement::NativeWithHostBridge,
    credential: "fixture",
    locate: |_, exe, _| Some(exe.into()),
    configure: |_, _, _| panic!("unexpected legacy configure"),
    exchange: |_, _, _| panic!("unexpected legacy exchange"),
};

const SPEC: NativeSpec = NativeSpec {
    base: &BASE,
    configure: |cmd, home, key, store| {
        assert!(home != store);
        assert!(!key.is_empty());
        cmd.arg(store);
        Ok(())
    },
    exchange: |rpc, run, base, store| {
        Box::pin(async move {
            assert!(!base.contains("worker_chat"));
            let Response::Open {
                store: actual,
                restore,
            } = rpc.native_request(run, Request::Open).await?
            else {
                return Err(Code::Protocol);
            };
            assert!(store == actual && restore.is_some() == run.follow_up.is_some());
            rpc.send(&json!({"restore":restore})).await?;
            let reply = rpc.next().await?;
            let ready = Request::Ready {
                id: reply["id"].as_str().ok_or(Code::Protocol)?.to_owned(),
                policy: [2; 32],
                bridge_context: None,
            };
            let Response::Prompt { history } = rpc.native_request(run, ready).await? else {
                return Err(Code::Protocol);
            };
            let prompt = run.prompt_with_native(base, history)?;
            rpc.dispatch(&json!({"prompt":prompt}), |_| false).await?;
            let reply = rpc.next().await?;
            rpc.visible(&reply["text"])
        })
    },
};

fn install(f: &Case) {
    let registry: Value = serde_json::from_str(include_str!(
        "../../../../contracts/agents/registry-baseline.json"
    ))
    .unwrap();
    let key = format!("linux-{}", std::env::consts::ARCH);
    let distribution = &registry["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "antigravity-acp")
        .unwrap()["distribution"]["binary"];
    let checksum = distribution[&key]["sha256"].as_str().unwrap();
    let base = f.data.join("harnesses/antigravity");
    let op = id();
    let dir = base.join("versions").join(&op);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("antigravity");
    let code = include_bytes!("rpc_peer.py");
    fs::write(&exe, code).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let manifest = json!({
        "op":op, "version":BASE.version, "relative":"antigravity", "npm_tree":null,
        "sha256":format!("{:x}", Sha256::digest(code)), "integrity":format!("sha256:{checksum}")
    });
    fs::write(dir.join("receipt.json"), manifest.to_string()).unwrap();
    fs::write(base.join("active.json"), manifest.to_string()).unwrap();
    let mut key = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(base.join("worker-auth.json"))
        .unwrap();
    write!(key, "{}", json!({"fixture":id()})).unwrap();
    fs::write(f.data.join("scenario"), "shared rpc").unwrap();
}

#[tokio::test]
async fn managed_rpc_refuses_group_fallback_and_delivers_only_after_both_acks() {
    for available in [false, true] {
        let (f, attempt) = seed("antigravity", "full_access", true).await;
        install(&f);
        scopes::recover(
            &f.data,
            Arc::new(ManagerStub {
                available,
                live: Mutex::default(),
            }),
        )
        .unwrap();
        let backend = dispatch::Backend {
            capability: Arc::new(|h| worker_rpc::describe(h, &BASE)),
            port: Arc::new(|_, _, _| panic!("native selection downgraded")),
        };
        let entry = Registration {
            port: |h, store| worker_rpc::native_port(h, &SPEC, store),
            ..full("antigravity")
        };
        let h = harnesses::open(&f.data).unwrap();
        let (legacy, gate) = dispatch::ports(h.clone(), vec![backend], vec![entry]).unwrap();
        let s = worker_execution::open(f.data.clone(), legacy)
            .unwrap()
            .with_native_gate(gate);
        chat(&f.db());
        let pump = start(&s);
        wait(|| f.count("worker_runs WHERE reaped=1") == 1).await;
        let trace = f.data.join("rpc-trace");
        if available {
            assert_eq!(f.count("worker_native_boundaries"), 1);
            queue(&f, &attempt);
            f.release_gate();
            wait(|| f.count("worker_runs WHERE reaped=1") == 2).await;
            assert_eq!(f.count("worker_native_boundaries"), 2);
            assert_eq!(
                page(&f).await["replies"][1]["context_origin"],
                "native_resume"
            );
            assert_eq!(
                fs::read_to_string(trace).unwrap(),
                "start\nopen\nprompt\nstart\nrestore\nprompt\n"
            );
        } else {
            assert!(
                !trace.exists(),
                "group-only fallback executed a native peer"
            );
            assert_eq!(f.count("worker_runs WHERE dispatch='not_dispatched'"), 1);
            assert_eq!(f.count("worker_native_dispatches"), 0);
        }
        stop(pump).await;
        tokio::time::timeout(Duration::from_secs(2), h.shutdown())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            fs::read_dir(f.data.join("harnesses/antigravity/worker-homes"))
                .unwrap()
                .count(),
            0
        );
    }
}
