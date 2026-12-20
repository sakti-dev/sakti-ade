//! Canonical path key for snapshot retention.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Location {
    Disk(PathBuf),
}

impl Location {
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Disk(path) => path.to_str(),
        }
    }

    pub fn display(&self) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Disk(path) => path.to_string_lossy(),
        }
    }

    pub(crate) fn capacity(&self) -> usize {
        match self {
            Self::Disk(path) => path.capacity(),
        }
    }
}

impl From<PathBuf> for Location {
    fn from(path: PathBuf) -> Self {
        Self::Disk(path)
    }
}

impl From<&Path> for Location {
    fn from(path: &Path) -> Self {
        Self::Disk(path.to_path_buf())
    }
}
