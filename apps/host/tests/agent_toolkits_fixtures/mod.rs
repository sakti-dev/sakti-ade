//! Drive the unmodified Host, with a closed PATH and one controlled ACP peer.
use crate::support::{Case, id, until};
use reqwest::{Client, Method};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

pub struct Host {
    child: Child,
    origin: String,
    client: Client,
    log: std::path::PathBuf,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Host {
    pub async fn start(case: &Case) -> Self {
        Self::launch(case, None, None).await
    }

    pub async fn live_pi(case: &Case, model: &str) -> Self {
        Self::launch(case, Some(model), None).await
    }

    pub async fn live_vibe(case: &Case, executable: &Path) -> Self {
        Self::launch(case, None, Some(executable)).await
    }

    async fn launch(case: &Case, model: Option<&str>, vibe: Option<&Path>) -> Self {
        let root = &case.0;
        let peer = root.join("agent");
        let python = fs::read_link(root.join("python3")).unwrap();
        let script = format!("#!{}\n{}", python.display(), include_str!("peer.py"));
        fs::write(&peer, script).unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
        let log = root.join(id());
        let mut command = Command::new(env!("CARGO_BIN_EXE_sakti-host"));
        command
            .env_clear()
            .envs(std::env::var_os("SAKTI_CODEDB_BIN").map(|bin| ("SAKTI_CODEDB_BIN", bin)))
            .env("PATH", root)
            .env("HOME", root)
            .env("TOKIO_WORKER_THREADS", "2")
            .env("SAKTI_HOST_ADDR", "127.0.0.1:0")
            .env("SAKTI_HOST_DATA_DIR", root.join("data"))
            .env("SAKTI_VIBE_ACP_BIN", peer)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log).unwrap());
        let pi_peer = root.join("onboarding-pi-peer");
        if pi_peer.is_file() {
            command.env("SAKTI_PI_BIN", pi_peer);
        }
        if let Some(model) = model {
            command
                .env_remove("SAKTI_VIBE_ACP_BIN")
                .env("SAKTI_PLAN_PI_MODEL", model);
            for key in [
                "PATH",
                "PI_CODING_AGENT_DIR",
                "OPENAI_API_KEY",
                "ANTHROPIC_API_KEY",
                "GEMINI_API_KEY",
                "MISTRAL_API_KEY",
                "OPENROUTER_API_KEY",
                "SSL_CERT_FILE",
                "SSL_CERT_DIR",
                "RUST_LOG",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
        }
        if let Some(executable) = vibe {
            assert!(executable.is_absolute() && executable.is_file());
            command.env("SAKTI_VIBE_ACP_BIN", executable);
            for key in [
                "PATH",
                "HOME",
                "VIBE_HOME",
                "XDG_CONFIG_HOME",
                "XDG_RUNTIME_DIR",
                "DBUS_SESSION_BUS_ADDRESS",
                "PYTHON_KEYRING_BACKEND",
                "MISTRAL_API_KEY",
                "SSL_CERT_FILE",
                "SSL_CERT_DIR",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    command.env(key, value);
                }
            }
        }
        let child = command.spawn().unwrap();
        let mut host = Self {
            child,
            origin: String::new(),
            log: log.clone(),
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
        };
        until(
            || {
                let lines = fs::read_to_string(&log).unwrap();
                assert!(host.child.try_wait().unwrap().is_none(), "{lines}");
                for line in lines.lines() {
                    if let Ok(row) = serde_json::from_str::<Value>(line)
                        && row["fields"]["event"] == "host_started"
                    {
                        let address = row["fields"]["address"].as_str().unwrap();
                        host.origin = format!("http://{address}");
                        return true;
                    }
                }
                false
            },
            "Host startup",
        )
        .await;
        if root.join("orchestration-provider").is_file() {
            let observation = host
                .post("/v1/agents/mistral-vibe/probe", &Value::Null, 200)
                .await;
            assert_eq!(observation["status"], "ready", "{observation}");
        }
        host
    }

    pub async fn request(&self, method: Method, path: &str, body: &Value, code: u16) -> Value {
        let response = self
            .client
            .request(method, format!("{}{path}", self.origin))
            .header("Content-Type", "application/json")
            .body(if body.is_null() {
                String::new()
            } else {
                body.to_string()
            })
            .send()
            .await
            .unwrap();
        let status = response.status();
        let value: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
        assert_eq!(status, code, "{path}: {value}");
        value
    }

    pub async fn get(&self, path: &str) -> Value {
        self.request(Method::GET, path, &Value::Null, 200).await
    }

    pub fn reference_call_events(&self) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .map(|line| line["fields"].clone())
            .filter(|fields| {
                fields["event"].as_str().is_some_and(|event| {
                    event.starts_with("specify_reference_call_")
                        || event == "lifecycle_tools_unavailable"
                })
            })
            .collect()
    }

    pub async fn post(&self, path: &str, body: &Value, code: u16) -> Value {
        self.request(Method::POST, path, body, code).await
    }

    pub async fn poll(&self, path: &str, ready: impl Fn(&Value) -> bool) -> Value {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let value = self.get(path).await;
                if ready(&value) {
                    return value;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "Timed out: {path}\n{}\n{}",
                fs::read_to_string(&self.log).unwrap_or_default(),
                fs::read_to_string(self.log.with_file_name("peer-error")).unwrap_or_default()
            )
        })
    }

    pub async fn stop(mut self) {
        // SAFETY: This test owns the unreaped process.
        assert_eq!(
            unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) },
            0
        );
        until(|| self.child.try_wait().unwrap().is_some(), "Host exit").await;
        let status = self.child.wait().unwrap();
        assert!(
            status.success(),
            "{status}: {}",
            fs::read_to_string(&self.log).unwrap()
        );
    }
}
