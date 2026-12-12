use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::File,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Component, Path},
};

use crate::{
    ChangeContent, ChangeKind, Changes,
    DiffError::{self, ChangedDuringRead, GitFailed, WorktreeUnavailable},
    FileChange, Limits, MissionDiff,
    files::{Observation, bounded_text, prefix},
    git::Git,
};

const LIST_BYTES: usize = 4 * 1024 * 1024;
const MAX_FILES: usize = 8192;
const MAX_PATH: usize = 4096;
const MAX_PATCH: usize = 1024 * 1024;

#[derive(Clone, Copy)]
enum Range<'a> {
    Integrated(&'a str, &'a str),
    Staged(&'a str),
    Unstaged,
    Untracked,
}

impl<'a> Range<'a> {
    fn args(self, patch: bool) -> Vec<&'a str> {
        if matches!(self, Self::Untracked) {
            return vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
        }
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-relative",
            "--no-color",
            "--ignore-submodules=dirty",
            "--submodule=short",
            "-z",
        ];
        if patch {
            args.extend(["--numstat", "--patch"]);
        } else {
            args.extend(["--raw", "--no-abbrev"]);
        }
        match self {
            Self::Integrated(base, head) => args.extend([base, head]),
            Self::Staged(head) => args.extend(["--cached", head]),
            Self::Unstaged | Self::Untracked => (),
        }
        args.push("--");
        args
    }

    fn patch(self, git: &Git<'_>, path: &OsStr, limit: usize) -> Result<ChangeContent, DiffError> {
        // One literal path, one NUL-terminated numstat record, then NUL and
        // patch. Numstat classifies binaries even if no patch bytes remain.
        let cap = limit + path.len() + 128;
        let out = git.capture(&self.args(true), Some(path), cap)?;
        let Some(end) = out.bytes.iter().position(|b| *b == 0) else {
            return Ok(ChangeContent::Unavailable);
        };
        let mut fields = out.bytes[..end].splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(name)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Ok(ChangeContent::Unavailable);
        };
        if name != path.as_bytes() {
            return Ok(ChangeContent::Unavailable);
        }
        if added == b"-" || removed == b"-" {
            return Ok(ChangeContent::Binary);
        }
        let Some(bytes) = out.bytes[end + 1..].strip_prefix(b"\0") else {
            return Ok(ChangeContent::Unavailable);
        };
        if bytes.is_empty() || bytes.contains(&0) {
            return Ok(ChangeContent::Unavailable);
        }
        Ok(match prefix(bytes, out.clipped) {
            Some(text) => bounded_text(text, out.clipped, limit),
            None => ChangeContent::Binary,
        })
    }
}

#[derive(PartialEq, Eq)]
struct Entry {
    kind: ChangeKind,
    special: bool,
    observation: Option<Observation>,
}

impl Entry {
    fn from_raw(header: &[u8]) -> Result<Self, DiffError> {
        let mut fields = header
            .strip_prefix(b":")
            .ok_or(GitFailed)?
            .split(|b| *b == b' ');
        let old = fields.next().ok_or(GitFailed)?;
        let new = fields.next().ok_or(GitFailed)?;
        let kind = match fields.nth(2).ok_or(GitFailed)? {
            b"A" => ChangeKind::Added,
            b"M" => ChangeKind::Modified,
            b"D" => ChangeKind::Deleted,
            b"T" => ChangeKind::TypeChanged,
            b"U" => ChangeKind::Unmerged,
            _ => ChangeKind::Other,
        };
        Ok(Self {
            kind,
            special: [old, new]
                .iter()
                .any(|mode| *mode == b"160000" || *mode == b"120000")
                || matches!(kind, ChangeKind::Unmerged | ChangeKind::Other),
            observation: None,
        })
    }
}

// OsString (rather than PathBuf) gives deterministic byte ordering, including
// names which sort differently when compared component-by-component.
#[derive(PartialEq, Eq)]
struct Listing {
    files: BTreeMap<OsString, Entry>,
    incomplete: bool,
    raw: Vec<u8>,
}

impl Listing {
    fn capture(git: &Git<'_>, range: Range<'_>) -> Result<Self, DiffError> {
        let out = git.capture(&range.args(false), None, LIST_BYTES)?;
        let mut incomplete = out.clipped;
        let mut files = BTreeMap::<OsString, Entry>::new();
        let mut remaining = out.bytes.as_slice();
        while !remaining.is_empty() {
            git.check()?;
            if files.len() >= MAX_FILES {
                incomplete = true;
                break;
            }
            let entry = if matches!(range, Range::Untracked) {
                Entry {
                    kind: ChangeKind::Added,
                    special: false,
                    observation: None,
                }
            } else if let Some(header) = field(&mut remaining) {
                Entry::from_raw(header)?
            } else if out.clipped {
                break;
            } else {
                return Err(GitFailed);
            };
            let Some(name) = field(&mut remaining) else {
                if out.clipped {
                    break;
                }
                return Err(GitFailed);
            };
            if name.len() > MAX_PATH {
                incomplete = true;
                continue;
            }
            let name = OsStr::from_bytes(name);
            let path = Path::new(name);
            if name.is_empty()
                || path.is_absolute()
                || path
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                return Err(GitFailed);
            }
            // A conflict can produce U and M records for the same path.
            if files
                .get(name)
                .is_none_or(|e| e.kind != ChangeKind::Unmerged)
            {
                files.insert(name.to_owned(), entry);
            }
        }
        Ok(Self {
            files,
            incomplete,
            raw: out.bytes,
        })
    }

    fn observe(&mut self, git: &Git<'_>, root: &File, left: &mut usize) -> Result<(), DiffError> {
        for (path, entry) in &mut self.files {
            entry.observation = Some(Observation::capture(git, root, Path::new(path), left)?);
        }
        Ok(())
    }

    fn render(
        &self,
        git: &Git<'_>,
        range: Range<'_>,
        left: &mut Limits,
    ) -> Result<Changes, DiffError> {
        let mut changes = Changes {
            entries: Vec::new(),
            incomplete: self.incomplete || self.files.len() > left.max_entries,
        };
        for (path, entry) in self.files.iter().take(left.max_entries) {
            git.check()?;
            let cap = left
                .max_patch_bytes_per_file
                .min(left.max_total_patch_bytes);
            let content = if entry.special {
                ChangeContent::Unavailable
            } else if matches!(range, Range::Untracked) {
                entry
                    .observation
                    .as_ref()
                    .ok_or(GitFailed)?
                    .addition(Path::new(path), cap)
            } else {
                range.patch(git, path, cap)?
            };
            if let ChangeContent::Text { patch, .. } = &content {
                left.max_total_patch_bytes -= patch.len();
            }
            changes.entries.push(FileChange {
                path: path.into(),
                kind: entry.kind,
                content,
            });
        }
        left.max_entries -= changes.entries.len();
        Ok(changes)
    }
}

fn field<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let end = input.iter().position(|b| *b == 0)?;
    let (head, tail) = input.split_at(end);
    *input = &tail[1..];
    Some(head)
}

#[derive(PartialEq, Eq)]
struct Local {
    staged: Listing,
    unstaged: Listing,
    untracked: Listing,
}

impl Local {
    fn capture(git: &Git<'_>, head: &str) -> Result<Self, DiffError> {
        let root = File::options()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(git.root)
            .map_err(|_| WorktreeUnavailable)?;
        let staged = Listing::capture(git, Range::Staged(head))?;
        let mut unstaged = Listing::capture(git, Range::Unstaged)?;
        let mut untracked = Listing::capture(git, Range::Untracked)?;
        let mut sample_bytes = 32 * 1024 * 1024;
        unstaged.observe(git, &root, &mut sample_bytes)?;
        untracked.observe(git, &root, &mut sample_bytes)?;
        Ok(Self {
            staged,
            unstaged,
            untracked,
        })
    }
}

pub(crate) struct Plan<'a> {
    base: &'a str,
    head: &'a str,
    integrated: Listing,
    local: Local,
}

impl<'a> Plan<'a> {
    pub fn capture(git: &Git<'_>, base: &'a str, head: &'a str) -> Result<Self, DiffError> {
        Ok(Self {
            base,
            head,
            integrated: Listing::capture(git, Range::Integrated(base, head))?,
            local: Local::capture(git, head)?,
        })
    }

    pub fn recheck(&self, git: &Git<'_>) -> Result<(), DiffError> {
        if self.local != Local::capture(git, self.head)? {
            return Err(ChangedDuringRead);
        }
        Ok(())
    }

    pub fn render(&self, git: &Git<'_>, mut left: Limits) -> Result<MissionDiff, DiffError> {
        left.max_entries = left.max_entries.min(MAX_FILES);
        left.max_patch_bytes_per_file = left.max_patch_bytes_per_file.min(MAX_PATCH);
        left.max_total_patch_bytes = left.max_total_patch_bytes.min(16 * MAX_PATCH);
        Ok(MissionDiff {
            base_commit: self.base.to_owned(),
            head_commit: self.head.to_owned(),
            integrated: self.integrated.render(
                git,
                Range::Integrated(self.base, self.head),
                &mut left,
            )?,
            staged: self
                .local
                .staged
                .render(git, Range::Staged(self.head), &mut left)?,
            unstaged: self
                .local
                .unstaged
                .render(git, Range::Unstaged, &mut left)?,
            untracked: self
                .local
                .untracked
                .render(git, Range::Untracked, &mut left)?,
        })
    }
}
