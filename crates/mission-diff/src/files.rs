//! Descriptor-relative observations. Never follow a path component supplied
//! by a worktree or open a pipe, device, directory or symlink for contents.
use std::{
    fs::{File, Metadata},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Component, Path, PathBuf},
};

use crate::{ChangeContent, DiffError, git::Git};

#[derive(PartialEq, Eq)]
pub(crate) struct Stamp {
    device: u64,
    inode: u64,
    mode: u32,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for Stamp {
    fn from(meta: &Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
            mode: meta.mode(),
            size: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct Observation {
    stamp: Option<Stamp>,
    sample: Option<Vec<u8>>,
}

pub(crate) fn via_fd(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

pub(crate) fn pin(root: &File, path: &Path) -> io::Result<File> {
    let mut parent = root.try_clone()?;
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let mut flags = libc::O_PATH | libc::O_NOFOLLOW;
        if parts.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        parent = File::options()
            .read(true)
            .custom_flags(flags)
            .open(via_fd(&parent).join(name))?;
    }
    Ok(parent)
}

impl Observation {
    pub fn capture(
        git: &Git<'_>,
        root: &File,
        path: &Path,
        left: &mut usize,
    ) -> Result<Self, DiffError> {
        git.check()?;
        let mut observation = Self {
            stamp: None,
            sample: None,
        };
        let Ok(handle) = pin(root, path) else {
            return Ok(observation);
        };
        let Ok(meta) = handle.metadata() else {
            return Ok(observation);
        };
        observation.stamp = Some(Stamp::from(&meta));
        if !meta.is_file() || (*left == 0 && meta.len() != 0) {
            return Ok(observation);
        }
        // Only reopen the pinned regular inode, never its potentially changed name.
        let Ok(mut file) = File::open(via_fd(&handle)) else {
            return Ok(observation);
        };
        let mut bytes = Vec::new();
        let mut buf = [0; 16384];
        let cap = (*left).min(1024 * 1024);
        while bytes.len() < cap {
            git.check()?;
            let take = buf.len().min(cap - bytes.len());
            match file.read(&mut buf[..take]) {
                Ok(0) => break,
                Ok(n) => {
                    bytes.extend_from_slice(&buf[..n]);
                    *left -= n;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Ok(observation),
            }
        }
        if file.metadata().ok().as_ref().map(Stamp::from) != observation.stamp {
            return Err(DiffError::ChangedDuringRead);
        }
        observation.sample = Some(bytes);
        Ok(observation)
    }

    pub fn addition(&self, path: &Path, limit: usize) -> ChangeContent {
        let (Some(stamp), Some(sample)) = (&self.stamp, &self.sample) else {
            return ChangeContent::Unavailable;
        };
        if sample.contains(&0) {
            return ChangeContent::Binary;
        }
        let clipped = stamp.size > sample.len() as u64;
        let Some(text) = prefix(sample, clipped) else {
            return ChangeContent::Binary;
        };
        let mode = if stamp.mode & 0o111 == 0 {
            "100644"
        } else {
            "100755"
        };
        let name = quote(path);
        let mut patch = format!("diff --git \"a/{name}\" \"b/{name}\"\nnew file mode {mode}\n");
        if !text.is_empty() {
            let lines = text.split_inclusive('\n').count();
            patch.push_str(&format!(
                "--- /dev/null\n+++ \"b/{name}\"\n@@ -0,0 +1,{lines} @@\n"
            ));
            for line in text.split_inclusive('\n') {
                if patch.len() > limit {
                    break;
                }
                patch.push('+');
                patch.push_str(line);
            }
            if !clipped && !text.ends_with('\n') {
                patch.push_str("\n\\ No newline at end of file\n");
            }
        }
        bounded_text(&patch, clipped, limit)
    }
}

// Git's quoted header form. Never interpolate raw newlines into patch headers.
fn quote(path: &Path) -> String {
    use std::fmt::Write;
    let mut name = String::new();
    for &b in path.as_os_str().as_bytes() {
        match b {
            b'"' => name.push_str("\\\""),
            b'\\' => name.push_str("\\\\"),
            32..=126 => name.push(char::from(b)),
            _ => {
                let _ = write!(name, "\\{b:03o}");
            }
        }
    }
    name
}

pub(crate) fn prefix(bytes: &[u8], clipped: bool) -> Option<&str> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(e) if clipped && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).ok()
        }
        Err(_) => None,
    }
}

pub(crate) fn bounded_text(text: &str, clipped: bool, limit: usize) -> ChangeContent {
    let end = text.floor_char_boundary(limit.min(text.len()));
    ChangeContent::Text {
        patch: text[..end].to_owned(),
        truncated: clipped || end < text.len(),
    }
}
