//! Pure-Rust anchored `read` and `hashline_edit` engine.
//!
//! Ported from `/tmp/oh-my-pi/crates/edit` (`d2bc257862`).

pub mod diff;
pub mod engine;
pub mod error;
pub mod fuzzy;
pub mod modes;
pub mod scan;
pub mod store;
pub mod text;

pub use engine::Location;
pub use error::{EditError, EditResult, Rejection};
pub use modes::hashline::{
    HashlineEditOutcome, apply_single_file_edit, format_anchored_read, peek_single_section_path,
};
pub use store::{EditStore, Snapshot, file_hash};
