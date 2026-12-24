//! Opaque paging cursors for `worker.list` and `worker.read`.
//!
//! A cursor is a versioned, digest-checked envelope around the exact source a
//! page started from: the caller's stable scope binding for a list, and the
//! Worker, immutable attempt, byte offset and source digest for a read.
//!
//! Cursors are never authority. Every page re-resolves and re-authorizes the
//! same visible Workers from scratch, so a forged or foreign cursor can only
//! fail closed. The binding deliberately excludes the current turn ID: a later
//! authorized turn of the same conversation may continue a page it started.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const VERSION: &str = "v1";
const MAX_CURSOR: usize = 512;
const CHECK_LEN: usize = 24;

fn check(prefix: &str, payload: &str) -> String {
    let digest = format!(
        "{:x}",
        Sha256::digest(format!("{prefix}.{payload}").as_bytes())
    );
    digest[..CHECK_LEN].to_owned()
}

/// A short content fingerprint for a report source.
pub(super) fn digest(text: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
    digest[..CHECK_LEN].to_owned()
}

/// The stable identity a cursor is bound to. Two roles never share a page.
#[derive(Clone)]
pub(super) struct Binding {
    digest: String,
}

impl Binding {
    pub(super) fn new(kind: &str, conversation: Option<&str>) -> Self {
        Self {
            digest: check(
                "scope",
                &format!("{}\0{}", kind, conversation.unwrap_or("")),
            ),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListCursor {
    pub(super) scope: String,
    /// The last Worker already paged: `(bucket, ascending activity key, ID)`.
    /// The page resumes strictly after that tuple.
    pub(super) bucket: u32,
    pub(super) activity: i64,
    pub(super) worker: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadCursor {
    pub(super) scope: String,
    pub(super) worker: String,
    pub(super) attempt: String,
    pub(super) offset: u64,
    /// Fingerprint of the whole source. A source that changed invalidates the
    /// cursor instead of splicing two different texts together.
    pub(super) digest: String,
}

fn encode<T: Serialize>(tag: &str, value: &T) -> String {
    let Ok(raw) = serde_json::to_vec(value) else {
        return String::new();
    };
    let payload = URL_SAFE_NO_PAD.encode(raw);
    format!("{VERSION}.{tag}.{}.{payload}", check(tag, &payload))
}

fn decode<T: for<'de> Deserialize<'de>>(tag: &str, raw: &str) -> Option<T> {
    if raw.len() > MAX_CURSOR || raw.contains('\0') {
        return None;
    }
    let mut parts = raw.split('.');
    if parts.next()? != VERSION || parts.next()? != tag {
        return None;
    }
    let digest = parts.next()?;
    let payload = parts.next()?;
    if parts.next().is_some() || digest.len() != CHECK_LEN || check(tag, payload) != digest {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn list(binding: &Binding, bucket: u32, activity: i64, worker: &str) -> String {
    encode(
        "l",
        &ListCursor {
            scope: binding.digest.clone(),
            bucket,
            activity,
            worker: worker.to_owned(),
        },
    )
}

pub(super) fn resume_list(binding: &Binding, raw: &str) -> Option<ListCursor> {
    let cursor: ListCursor = decode("l", raw)?;
    (cursor.scope == binding.digest && bounded(&cursor.worker)).then_some(cursor)
}

pub(super) fn read(
    binding: &Binding,
    worker: &str,
    attempt: &str,
    offset: u64,
    digest: &str,
) -> String {
    encode(
        "r",
        &ReadCursor {
            scope: binding.digest.clone(),
            worker: worker.to_owned(),
            attempt: attempt.to_owned(),
            offset,
            digest: digest.to_owned(),
        },
    )
}

pub(super) fn resume_read(binding: &Binding, raw: &str) -> Option<ReadCursor> {
    let cursor: ReadCursor = decode("r", raw)?;
    (cursor.scope == binding.digest
        && bounded(&cursor.worker)
        && bounded(&cursor.attempt)
        && cursor.digest.len() == CHECK_LEN)
        .then_some(cursor)
}

fn bounded(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64
}

/// A page boundary on a UTF-8 character boundary, starting at `offset`.
///
/// Returns the exclusive end of the page. An offset past the text or inside a
/// code point is a stale cursor, never a silent re-read.
pub(super) fn page_end(text: &str, offset: u64, target: usize) -> Option<usize> {
    let start = usize::try_from(offset).ok()?;
    if start > text.len() || !text.is_char_boundary(start) {
        return None;
    }
    if start == text.len() {
        return Some(start);
    }
    let mut end = start.saturating_add(target).min(text.len());
    while end > start && !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == start {
        // A single character wider than the target still has to make progress.
        end = text[start..]
            .char_indices()
            .nth(1)
            .map_or(text.len(), |(index, _)| start + index);
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding() -> Binding {
        Binding::new("captain", Some("captain"))
    }

    #[test]
    fn cursors_are_opaque_bound_and_tamper_evident() {
        let b = binding();
        let cursor = read(&b, "worker", "attempt", 4096, &digest("report text"));
        assert!(!cursor.contains("worker") && !cursor.contains("attempt"));
        let resumed = resume_read(&b, &cursor).unwrap();
        assert_eq!(resumed.worker, "worker");
        assert_eq!(resumed.attempt, "attempt");
        assert_eq!(resumed.offset, 4096);
        assert_eq!(resumed.digest, digest("report text"));
        // Another role or conversation, a flipped byte, a wrong tag or junk is stale.
        assert!(resume_read(&Binding::new("leader", Some("conversation")), &cursor).is_none());
        assert!(resume_read(&Binding::new("captain", Some("other")), &cursor).is_none());
        let mut flipped = cursor.clone();
        let at = cursor.len() - 3;
        flipped.replace_range(
            at..at + 1,
            if &cursor[at..at + 1] == "A" { "B" } else { "A" },
        );
        assert!(resume_read(&b, &flipped).is_none());
        assert!(resume_read(&b, &cursor.replace(".r.", ".l.")).is_none());
        assert!(resume_read(&b, "v1.r.not-a-cursor").is_none());
        assert!(resume_read(&b, &"x".repeat(MAX_CURSOR + 1)).is_none());
        assert!(resume_list(&b, &list(&b, 0, -7, "worker")).is_some());
        assert!(resume_list(&b, &cursor).is_none());
    }

    #[test]
    fn a_changed_source_changes_its_fingerprint() {
        assert_eq!(digest("report"), digest("report"));
        assert_ne!(digest("report"), digest("report "));
        assert_eq!(digest("report").len(), CHECK_LEN);
    }

    #[test]
    fn pages_follow_character_boundaries_and_shrink_never_grow() {
        let text = "aé𝄞z";
        // 1 'a', 2 'é' bytes, 4 bytes for the clef, then 'z'.
        assert_eq!(&text[..page_end(text, 0, 2).unwrap()], "a");
        assert_eq!(&text[..page_end(text, 1, 2).unwrap()], "aé");
        assert_eq!(&text[..page_end(text, 3, 2).unwrap()], "aé𝄞");
        assert_eq!(page_end(text, 7, 4096), Some(8));
        assert_eq!(page_end(text, 8, 4096), Some(8));
        assert_eq!(page_end(text, 9, 4096), None);
        assert_eq!(page_end(text, 2, 4096), None, "inside a code point");
        // A one-byte target still advances over a four-byte character.
        let end = page_end(text, 3, 1).unwrap();
        assert_eq!(&text[3..end], "𝄞");
    }
}
