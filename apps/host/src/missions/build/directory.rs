//! Linux descriptor-relative access to Host-owned worktree directories.
use super::git::G;
use sakti_protocol::BuildPreparationError as E;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};

fn fail(_: io::Error) -> E {
    E::GitFailed
}

pub(crate) struct Dir(File);
impl Dir {
    fn open(p: &Path) -> io::Result<Self> {
        Ok(Self(
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(p)?,
        ))
    }
    pub(super) fn at(&self, n: &str) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd())).join(n)
    }
    pub(crate) fn walk(p: &Path, create: bool) -> G<Self> {
        if !p.is_absolute() {
            return Err(E::PathTaken);
        }
        let mut d = Self::open(Path::new("/")).map_err(fail)?;
        for part in p.components() {
            match part {
                Component::RootDir => (),
                Component::Normal(n) => {
                    let name = n.to_str().ok_or(E::PathTaken)?;
                    let path = d.at(name);
                    if create {
                        match fs::create_dir(&path) {
                            Ok(()) => d.0.sync_all().map_err(fail)?,
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                            Err(e) => return Err(fail(e)),
                        }
                    }
                    d = Self::open(&path).map_err(|_| E::PathTaken)?;
                }
                _ => return Err(E::PathTaken),
            }
        }
        Ok(d)
    }
    pub(crate) fn reserve(&self, leaf: &str) -> G<Self> {
        let p = self.at(leaf);
        fs::create_dir(&p).map_err(|_| E::PathTaken)?;
        self.0.sync_all().map_err(fail)?;
        Self::open(&p).map_err(fail)
    }
    pub(crate) fn identity(&self) -> G<String> {
        let m = self.0.metadata().map_err(fail)?;
        Ok(format!("{}:{}", m.dev(), m.ino()))
    }
}
