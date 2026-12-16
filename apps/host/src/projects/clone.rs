use std::{
    env,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use reqwest::Url;
use sakti_protocol::ProjectHttpErrorCode as Error;
use tokio::process::Command;

use crate::harnesses::ProcessTree;

pub(crate) async fn checkout(url: &str, destination: &str) -> Result<PathBuf, Error> {
    let url = Url::parse(url).map_err(|_| Error::InvalidRequest)?;
    if !matches!(url.scheme(), "https" | "ssh")
        || url.host_str().is_none()
        || url.password().is_some()
        || (url.scheme() == "https" && !url.username().is_empty())
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::InvalidRequest);
    }
    let name = url
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .ok_or(Error::InvalidRequest)?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    if name.is_empty()
        || name == "."
        || name.starts_with("..")
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        || name == ".git"
    {
        return Err(Error::InvalidRequest);
    }
    let parent = Path::new(destination);
    if !parent.is_absolute() {
        return Err(Error::InvalidRequest);
    }
    let parent = parent.canonicalize().map_err(|_| Error::InvalidRequest)?;
    let search = env::var_os("PATH").ok_or(Error::CloneFailed)?;
    let git = env::split_paths(&search)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("git"))
        .find(|path| path.is_file())
        .ok_or(Error::CloneFailed)?;
    let path = parent.join(name);
    std::fs::create_dir(&path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            Error::DestinationExists
        } else {
            Error::InvalidRequest
        }
    })?;

    let mut command = Command::new(git);
    command
        .current_dir(parent)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https:ssh")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CONFIG_COUNT", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "clone",
            "--no-recurse-submodules",
            "--",
            url.as_str(),
        ])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let result = match ProcessTree::spawn(command) {
        Ok(mut tree) => {
            drop(tree.child.stdin.take());
            let done = tokio::time::timeout(Duration::from_secs(180), tree.child.wait()).await;
            let success = matches!(done, Ok(Ok(status)) if status.success());
            tree.reap().await.is_ok() && success
        }
        Err(_) => false,
    };
    if !result {
        // Git usually removes partial output itself. Never recursively delete a user-visible folder.
        let _ = std::fs::remove_dir(&path);
        return Err(Error::CloneFailed);
    }
    Ok(path)
}
