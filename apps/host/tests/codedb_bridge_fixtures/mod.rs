use crate::codedb;
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::Child,
    task::JoinHandle,
    time::{sleep, timeout},
};
use uuid::Uuid;

fn git(dir: &Path, args: &[&str]) {
    let result = Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@localhost",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "{args:?}: {:?}", result.stderr);
}

fn private(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

pub struct Case {
    root: PathBuf,
    pub data: PathBuf,
    pub a: PathBuf,
    pub b: PathBuf,
    pub pin: PathBuf,
}

impl Case {
    pub fn new() -> Self {
        let root = env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(Uuid::new_v4().to_string());
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let repo = root.join("repo");
        let data = root.join("data");
        let mission = Uuid::new_v4();
        let workers = data
            .join("missions")
            .join(mission.to_string())
            .join("workers");
        let a = workers.join(Uuid::new_v4().to_string());
        let b = workers.join(Uuid::new_v4().to_string());
        let pin = data.join("tools/bin/codedb");
        fs::create_dir_all(pin.parent().unwrap()).unwrap();
        fs::create_dir_all(&workers).unwrap();
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join("main.rs"), "fn shared() {}\n").unwrap();
        fs::write(repo.join("tracked.rs"), "PRIVATE_SENTINEL").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "seed"]);
        fs::write(repo.join(".git/info/exclude"), "excluded.rs\n").unwrap();
        for (branch, tree) in [("alpha", &a), ("beta", &b)] {
            let attempt = tree.file_name().unwrap().to_str().unwrap();
            let name = format!("sakti/w/{mission}/{attempt}");
            git(
                &repo,
                &["worktree", "add", "-q", "-b", &name, tree.to_str().unwrap()],
            );
            fs::write(tree.join("main.rs"), format!("fn mark_{branch}() {{}}\n")).unwrap();
            fs::write(tree.join(".gitignore"), "ignored.rs\ntracked.rs\n").unwrap();
            fs::write(
                tree.join(".codedbignore"),
                "codedb_hidden.rs\n!ignored.rs\n",
            )
            .unwrap();
            fs::create_dir(tree.join("cache")).unwrap();
            fs::write(
                tree.join("cache/CACHEDIR.TAG"),
                "Signature: 8a477f597d28d172789f06886806bc55",
            )
            .unwrap();
            for name in [
                "ignored.rs",
                "excluded.rs",
                "codedb.snapshot",
                ".codedbrc",
                ".env",
                "codedb_hidden.rs",
                "cache/internal.rs",
            ] {
                fs::write(tree.join(name), "PRIVATE_SENTINEL").unwrap();
            }
            // Keep these tests independent of the invoking shell's umask.
            for p in tree.ancestors().take_while(|p| *p != root) {
                private(p);
            }
        }
        for dir in [
            repo.as_path(),
            &repo.join(".git"),
            &repo.join(".git/info"),
            &repo.join(".git/worktrees"),
            &data.join("tools"),
            &data.join("tools/bin"),
        ] {
            private(dir);
        }
        for child in fs::read_dir(repo.join(".git/worktrees")).unwrap() {
            private(&child.unwrap().path());
        }
        symlink(b.join("main.rs"), a.join("outside.rs")).unwrap();
        symlink(&b, a.join("sibling")).unwrap();
        fs::hard_link(b.join("excluded.rs"), a.join("alias.rs")).unwrap();
        let python = env::split_paths(&env::var_os("PATH").unwrap())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("python3"))
            .find(|p| p.is_file())
            .unwrap();
        fs::write(
            &pin,
            format!("#!{}\n{}", python.display(), include_str!("peer.py")),
        )
        .unwrap();
        private(&pin);
        Self {
            root,
            data,
            a,
            b,
            pin,
        }
    }

    pub async fn connect(&self, tree: &Path) -> Client {
        let (client, server) = tokio::io::duplex(128 * 1024);
        let task = tokio::spawn(codedb::controlled(
            self.data.clone(),
            tree.to_owned(),
            self.pin.clone(),
            server,
        ));
        let (read, write) = tokio::io::split(client);
        Client::start(Box::new(read), Box::new(write), Server::Peer(task)).await
    }

    pub async fn real(&self, tree: &Path) -> Client {
        let descriptor = codedb::worker_server(&self.data, tree)
            .expect("verify pin, Git, directory permissions, Landlock ABI and linked tree");
        assert_eq!(
            descriptor.command,
            Path::new(env!("CARGO_BIN_EXE_sakti-host"))
        );
        let mut child = tokio::process::Command::new(&descriptor.command)
            .current_dir(tree)
            .args(descriptor.args)
            .env_clear()
            .env("MISTRAL_API_KEY", "DUMMY_TEST_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let read = child.stdout.take().unwrap();
        let write = child.stdin.take().unwrap();
        Client::start(Box::new(read), Box::new(write), Server::Host(child)).await
    }

    pub async fn blocked(&self) -> (PathBuf, String) {
        timeout(Duration::from_secs(8), async {
            loop {
                if let Ok(entries) = fs::read_dir(self.data.join("tools/codedb")) {
                    for entry in entries.flatten() {
                        let home = entry.path().join("home");
                        if let Ok(pid) = fs::read_to_string(home.join("blocked"))
                            && pid.parse::<u32>().is_ok()
                        {
                            return (home, pid);
                        }
                    }
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

enum Server {
    Peer(JoinHandle<std::io::Result<()>>),
    Host(Child),
}

pub struct Client {
    output: BufReader<Box<dyn AsyncRead + Unpin>>,
    input: Box<dyn AsyncWrite + Unpin>,
    server: Server,
}

impl Client {
    async fn start(
        read: Box<dyn AsyncRead + Unpin>,
        write: Box<dyn AsyncWrite + Unpin>,
        server: Server,
    ) -> Self {
        let mut client = Self {
            output: BufReader::new(read),
            input: write,
            server,
        };
        let init = client
            .request(
                "initialize",
                json!({
                    "protocolVersion":"2025-11-25","capabilities":{"roots":{"listChanged":true}},
                    "clientInfo":{"name":"fixture","version":"1"}
                }),
            )
            .await;
        assert_eq!(init["result"]["serverInfo"]["name"], "codedb");
        client
            .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await;
        client
    }

    pub async fn raw(&mut self, bytes: &[u8]) {
        self.input.write_all(bytes).await.unwrap();
        self.input.flush().await.unwrap();
    }

    pub async fn send(&mut self, frame: Value) {
        self.raw(format!("{frame}\n").as_bytes()).await;
    }

    pub async fn read(&mut self) -> Value {
        let mut line = String::new();
        timeout(Duration::from_secs(16), self.output.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).expect("expected JSON-RPC, not Host logs or EOF")
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":"client","method":method,"params":params}))
            .await;
        let reply = self.read().await;
        assert_eq!(reply["id"], "client");
        reply
    }

    pub async fn call(&mut self, name: &str, args: Value) -> Value {
        self.request(
            "tools/call",
            json!({"name":name,"arguments":args,
            "_meta":{"progressToken":"do-not-forward"}}),
        )
        .await
    }

    pub async fn search(&mut self, needle: &str) -> String {
        let r = self.call("codedb_search", json!({"query":needle})).await;
        assert_eq!(r["result"]["isError"], false, "{r}");
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    pub async fn close(mut self) {
        self.input.shutdown().await.unwrap();
        drop(self.input);
        timeout(Duration::from_secs(3), async {
            match self.server {
                Server::Peer(task) => task.await.unwrap().unwrap(),
                Server::Host(mut child) => assert!(child.wait().await.unwrap().success()),
            }
        })
        .await
        .unwrap();
    }
}
