use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::Serialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::watch,
};
use uuid::Uuid;

use super::{super::super::process::Tree, Error, Result, discovery::Script};

const OUTPUT_LIMIT: usize = 24 * 1024;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Running,
    Finished,
    Failed,
    Stopped,
    CleanupFailed,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Outcome {
    pub state: State,
    pub exit_code: Option<i32>,
}

#[derive(Serialize)]
pub(super) struct Snapshot {
    pub script_id: String,
    pub name: String,
    pub command: String,
    pub run_id: String,
    #[serde(flatten)]
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

pub(super) struct Run {
    id: Uuid,
    script: Script,
    stop: watch::Sender<bool>,
    outcome: watch::Receiver<Outcome>,
    output: Arc<Mutex<VecDeque<u8>>>,
}

impl Run {
    pub fn launch(root: &Path, cwd: &Path, manager: &str, script: Script) -> Result<Self> {
        let id = Uuid::new_v4();
        let mut cmd = if let Some(configured_cwd) = &script.cwd {
            let mut command = Command::new("/bin/sh");
            command
                .current_dir(configured_cwd)
                .args(["-c", &script.command]);
            command
        } else {
            let mut command = Command::new(manager);
            command.current_dir(cwd).args(["run", &script.name]);
            command
        };
        cmd.env("TERM", "dumb").env("NO_COLOR", "1");
        let tree = Tree::script(cmd, root, &id.to_string()).map_err(|_| Error::Launch)?;
        Self::track(id, script, tree)
    }

    pub(super) fn launch_scoped(
        root: &Path,
        mount: &Path,
        cwd: &Path,
        manager: &str,
        script: Script,
        stop: watch::Receiver<bool>,
    ) -> Result<Self> {
        use std::ffi::OsString;
        let id = Uuid::new_v4();
        let args = if script.cwd.is_some() {
            vec![OsString::from("-c"), OsString::from(&script.command)]
        } else {
            vec![
                OsString::from("-c"),
                OsString::from("exec \"$1\" run \"$2\""),
                OsString::from("script"),
                OsString::from(manager),
                OsString::from(&script.name),
            ]
        };
        let cmd = super::super::workspace::bash::sandbox(mount, cwd, &args, None, true, || {
            !*stop.borrow()
        })
        .map_err(|_| Error::Unavailable)?;
        if *stop.borrow() {
            return Err(Error::Unauthorized);
        }
        let tree =
            Tree::required_scope(cmd, root, Some(&id.to_string())).map_err(|_| Error::Launch)?;
        Self::track(id, script, tree)
    }

    fn track(id: Uuid, script: Script, mut tree: Tree) -> Result<Self> {
        let output = Arc::new(Mutex::new(VecDeque::new()));
        let stdout = tree.child.stdout.take().ok_or(Error::Launch)?;
        let stderr = tree.child.stderr.take().ok_or(Error::Launch)?;
        let (stop, mut cancel) = watch::channel(false);
        let (done, outcome) = watch::channel(Outcome {
            state: State::Running,
            exit_code: None,
        });
        let buffer = output.clone();
        tokio::spawn(async move {
            let mut out = tokio::spawn(capture(stdout, buffer.clone()));
            let mut err = tokio::spawn(capture(stderr, buffer));
            let mut outcome = tokio::select! {
                biased;
                _ = cancel.wait_for(|stop| *stop) => Outcome { state: State::Stopped, exit_code: None },
                result = tree.child.wait() => match result {
                    Ok(exit) => Outcome {
                        state: if exit.success() { State::Finished } else { State::Failed },
                        exit_code: exit.code(),
                    },
                    Err(_) => Outcome { state: State::Failed, exit_code: None },
                }
            };
            if tree.reap().await.is_err() {
                outcome.state = State::CleanupFailed;
            }
            // Normally EOF follows reaping. A broken pipe must not hold a stop request open.
            if tokio::time::timeout(Duration::from_millis(300), async {
                let _ = tokio::join!(&mut out, &mut err);
            })
            .await
            .is_err()
            {
                out.abort();
                err.abort();
                outcome.state = State::CleanupFailed;
            }
            done.send_replace(outcome);
        });
        Ok(Self {
            id,
            script,
            stop,
            outcome,
            output,
        })
    }

    pub fn occupied(&self) -> bool {
        matches!(
            self.outcome.borrow().state,
            State::Running | State::CleanupFailed
        )
    }

    pub fn outcome(&self) -> Outcome {
        *self.outcome.borrow()
    }

    pub fn snapshot(&self, include_output: bool) -> Snapshot {
        Snapshot {
            script_id: self.script.id.clone(),
            name: self.script.name.clone(),
            command: self.script.command.clone(),
            run_id: self.id.to_string(),
            outcome: self.outcome(),
            output: include_output.then(|| {
                let mut bytes = self.output.lock().unwrap_or_else(|e| e.into_inner());
                String::from_utf8_lossy(bytes.make_contiguous()).into_owned()
            }),
        }
    }

    pub fn request_stop(&self) {
        self.stop.send_replace(true);
    }

    pub async fn stopped(&self) -> Result<()> {
        let mut outcome = self.outcome.clone();
        let result = outcome
            .wait_for(|value| !matches!(value.state, State::Running))
            .await
            .map_err(|_| Error::Cleanup)?;
        if matches!(result.state, State::CleanupFailed) {
            return Err(Error::Cleanup);
        }
        Ok(())
    }
}

async fn capture(mut reader: impl AsyncRead + Unpin, output: Arc<Mutex<VecDeque<u8>>>) {
    let mut buffer = [0; 4096];
    while let Ok(count @ 1..) = reader.read(&mut buffer).await {
        let mut output = output.lock().unwrap_or_else(|e| e.into_inner());
        let excess = (output.len() + count).saturating_sub(OUTPUT_LIMIT);
        output.drain(..excess);
        output.extend(&buffer[..count]);
    }
}
