//! A separate stdio endpoint, not a grant to the Plan/Specify toolkit port.
//! Discovery is local. Only checked calls can start the upstream process.
pub(super) mod backend;
pub(crate) mod evidence;
mod isolation;
mod protocol;
pub(super) mod schema;
pub(super) mod scope;
pub(crate) mod terminal;
pub(super) mod view;

use std::{
    ffi::OsString,
    fs::File,
    io,
    os::{fd::AsFd, unix::fs::FileTypeExt},
    path::{Path, PathBuf},
    process::ExitCode,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{UnixStream, unix::pipe},
};

pub(crate) const SERVER_NAME: &str = "codedb";
const SWITCH: &str = "--internal-worker-codedb";
const PIN: &str = "0.2.5866";

pub(crate) struct WorkerServer {
    pub(crate) command: PathBuf,
    pub(crate) args: Vec<OsString>,
}

pub(crate) fn worker_server(data_root: &Path, worktree: &Path) -> Option<WorkerServer> {
    // Standalone integration crates mount this module under their own
    // harness. Never use a test-runner executable as the stdio Host.
    #[cfg(test)]
    let command = PathBuf::from(option_env!("CARGO_BIN_EXE_sakti-host")?);
    #[cfg(not(test))]
    let command = std::env::current_exe().ok()?;
    if !scope::executable(&command) || command.starts_with(data_root.join("missions")) {
        return None;
    }
    let git = scope::host_git(data_root)?;
    let scope = scope::Scope::open(data_root, worktree, &git).ok()?;
    Some(WorkerServer {
        command,
        args: vec![
            SWITCH.into(),
            data_root.into(),
            worktree.into(),
            git.into(),
            scope.stamp.into(),
        ],
    })
}

// Node can back stdio with socket pairs; ACP subprocesses normally use pipes.
// Keep both asynchronous: a wedged provider must not pin a backend forever.
fn socket(file: File) -> io::Result<UnixStream> {
    let stream = std::os::unix::net::UnixStream::from(std::os::fd::OwnedFd::from(file));
    stream.set_nonblocking(true)?;
    UnixStream::from_std(stream)
}

fn from_args(args: &[OsString]) -> io::Result<Option<scope::Scope>> {
    let [data, tree, git, expected] = args else {
        return Err(io::Error::other("bad descriptor"));
    };
    let scope = scope::Scope::open(Path::new(data), Path::new(tree), Path::new(git))
        .ok()
        .filter(|scope| expected.to_str() == Some(scope.stamp.as_str()));
    Ok(scope)
}

async fn serve(args: &[OsString]) -> io::Result<()> {
    let scope = from_args(args)?;
    let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    let rx: Box<dyn AsyncRead + Unpin + Send> = if input.metadata()?.file_type().is_socket() {
        Box::new(socket(input)?)
    } else {
        Box::new(pipe::Receiver::from_file(input)?)
    };
    let tx: Box<dyn AsyncWrite + Unpin + Send> = if output.metadata()?.file_type().is_socket() {
        Box::new(socket(output)?)
    } else {
        Box::new(pipe::Sender::from_file(output)?)
    };
    protocol::serve(scope, false, rx, tx).await
}

pub(crate) async fn entry() -> Option<ExitCode> {
    if let Some(status) = terminal::entry().await {
        return Some(status);
    }
    let mut args = std::env::args_os().skip(1);
    if args.next()? != SWITCH {
        return None;
    }
    Some(match serve(&args.collect::<Vec<_>>()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!(r#"{{"event":"worker_codedb_unavailable"}}"#);
            ExitCode::FAILURE
        }
    })
}

// Only these stable classifications may cross the provider boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Unavailable,
    Busy,
    Cold,
    Stale,
    Scope,
    Timeout,
}

impl From<io::Error> for Failure {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

pub(crate) type Result<T> = std::result::Result<T, Failure>;

#[cfg(test)]
pub(crate) async fn controlled(
    data: PathBuf,
    tree: PathBuf,
    peer: PathBuf,
    stream: tokio::io::DuplexStream,
) -> io::Result<()> {
    let scope = scope::Scope::controlled(&data, &tree, peer).ok();
    let (rx, tx) = tokio::io::split(stream);
    protocol::serve(scope, false, rx, tx).await
}
