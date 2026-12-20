//! `hashline` mode: `[path#TAG]` sections of line-anchored ops.
//!
//! Ported from `/tmp/oh-my-pi/crates/edit/src/modes/hashline` (`d2bc257862`),
//! scoped to v1 single-file edits without AST block ops or cross-call registers.

pub mod apply;
pub mod block;
pub mod clipboard;
pub mod format;
pub mod input;
pub mod messages;
pub mod mismatch;
pub mod parser;
pub mod prefixes;
pub mod recovery;
pub mod syntax;
pub mod tokenizer;
pub mod types;

use std::collections::BTreeSet;

use similar::TextDiff;

use self::{
    apply::{ApplyOptions, apply_edits},
    block::{has_block_edit, resolve_block_edits},
    format::{format_hashline_header, format_numbered_line},
    input::{Patch, PatchSection, SplitOptions},
    messages::{anchored_context_lines, format_context_rows, unseen_lines_message},
    mismatch::{
        MismatchDetails, format_header_only_message, mismatch_context_lines, mismatch_error,
    },
    recovery::{RecoveryArgs, Relocation, relocate_lines, try_recover},
    types::Edit,
};
use crate::{
    engine::Location,
    error::{EditError, EditResult, Rejection},
    store::{EditStore, file_hash, payload_hash},
    text::{detect_line_ending, normalize_to_lf, restore_line_endings, strip_bom},
};

/// Result of applying a single-file hashline edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashlineEditOutcome {
    pub path: String,
    pub tag: String,
    pub before_lf: String,
    pub after_lf: String,
    pub disk_text: String,
    pub first_changed_line: Option<u32>,
    pub edits_applied: usize,
    pub warnings: Vec<String>,
    pub diff: String,
    pub updated_excerpt: String,
}

/// Format an anchored `read` view (`[path#TAG]\nN:line...`) and record the
/// snapshot and displayed line numbers in `store`.
pub fn format_anchored_read(
    display_path: &str,
    full_raw_text: &str,
    displayed_lines: &[(u32, &str)],
    store: &EditStore,
    canonical: &Location,
) -> (String, String) {
    let (_, without_bom) = strip_bom(full_raw_text);
    let normalized = normalize_to_lf(without_bom);
    let seen: Vec<u32> = displayed_lines.iter().map(|(n, _)| *n).collect();
    let tag = store.record(canonical, &normalized, Some(&seen));
    let mut out = format_hashline_header(display_path, &tag);
    for &(line_no, text) in displayed_lines {
        out.push('\n');
        out.push_str(&format_numbered_line(line_no, text));
    }
    (tag, out)
}

/// Extract the target file path from a single-file hashline patch before
/// opening or locking the file on disk.
pub fn peek_single_section_path(input: &str) -> EditResult<String> {
    let patch = Patch::parse(input, &SplitOptions::default())?;
    if patch.sections.is_empty() {
        if let Some(path) = input::first_header_path(input, &SplitOptions::default()) {
            return Ok(path);
        }
        return Err(EditError::parse("No hashline sections found in input."));
    }
    if patch.sections.len() > 1 {
        return Err(EditError::apply(
            "hashline_edit accepts a single file section [path#TAG] per call; use separate calls or apply_patch for multi-file edits.",
        ));
    }
    Ok(patch.sections[0].path.clone())
}

/// Diagnostic for a clean, byte-identical hashline apply.
pub fn no_change_diagnostic(path: &str) -> String {
    format!(
        "Edits to {path} parsed and applied cleanly, but produced no change: your body row(s) are \
         byte-identical to the file at the targeted lines. The bug is somewhere else — re-read the \
         file before issuing another edit. Do NOT widen the payload or add lines; verify the anchor \
         first."
    )
}

/// Escalated diagnostic for a repeated identical no-op payload.
pub fn no_change_loop_diagnostic(path: &str, count: u32) -> String {
    format!(
        "STOP. Edits to {path} have been a byte-identical no-op {count} times in a row — the patch \
         body matches the file at the targeted lines and the soft hint did not break the cycle. \
         Cease re-issuing this payload. Either the intended change is already on disk (move on), or \
         your anchor is wrong (re-read the file with `read` to observe the current line numbers and \
         tag, then author a different edit). This exact payload will keep being rejected until it \
         changes."
    )
}

/// Parse, validate, and apply a single-file hashline edit against `raw_disk_text`.
pub fn apply_single_file_edit(
    input: &str,
    canonical: &Location,
    raw_disk_text: &str,
    store: &EditStore,
    enforce_seen_lines: bool,
) -> EditResult<HashlineEditOutcome> {
    let patch = Patch::parse(input, &SplitOptions::default())?;
    if patch.sections.is_empty() {
        if let Some(path) = input::first_header_path(input, &SplitOptions::default()) {
            let (_, without_bom) = strip_bom(raw_disk_text);
            let normalized = normalize_to_lf(without_bom);
            return Err(EditError::rejected(
                Rejection::HeaderOnly,
                format_header_only_message(&path, &file_hash(&normalized)),
            ));
        }
        return Err(EditError::parse("No hashline sections found in input."));
    }
    if patch.sections.len() > 1 {
        return Err(EditError::apply(
            "hashline_edit accepts a single file section [path#TAG] per call; use separate calls or apply_patch for multi-file edits.",
        ));
    }
    let section = &patch.sections[0];
    let parsed = section.parse()?;
    if parsed.file_op.is_some() {
        return Err(EditError::apply(
            "Whole-file REM/MV operations are not supported in hashline_edit v1; use apply_patch or bash.",
        ));
    }
    if has_block_edit(&parsed.edits) {
        let _ = resolve_block_edits(&parsed.edits, &[], Some(&section.path))?;
    }
    if parsed.edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Paste { .. }
                | Edit::Cut {
                    register: Some(_),
                    ..
                }
        )
    }) {
        return Err(EditError::apply(
            "Clipboard register ops (@register / PASTE) are not supported in hashline_edit v1; use PUT N.=M:, PUT <N:, PUT >N:, or CUT N.=M.",
        ));
    }

    let (bom, without_bom) = strip_bom(raw_disk_text);
    let ending = detect_line_ending(without_bom);
    let normalized = normalize_to_lf(without_bom);
    let actual_hash = file_hash(&normalized);
    let mut warnings = parsed.warnings.clone();
    let mut ephemeral_clipboard = crate::store::Clipboard::default();

    let expected_hash = section.file_hash.as_deref().unwrap_or("");
    let applied = if expected_hash == actual_hash {
        if enforce_seen_lines {
            assert_seen_lines(section, canonical, store, &normalized)?;
        }
        apply_edits(
            &normalized,
            &parsed.edits,
            ApplyOptions {
                path: Some(&section.path),
                clipboard: Some(&mut ephemeral_clipboard),
                on_empty_paste: apply::EmptyPaste::Throw,
            },
        )?
    } else if !expected_hash.is_empty() {
        if let Some(recovered) = try_recover(
            store,
            RecoveryArgs {
                path: canonical,
                current_text: &normalized,
                file_hash: expected_hash,
                edits: &parsed.edits,
                clipboard: Some(&mut ephemeral_clipboard),
            },
        )? {
            warnings.extend(recovered.warnings);
            types::ApplyResult {
                text: recovered.text,
                first_changed_line: recovered.first_changed_line,
                warnings: Vec::new(),
                block_resolutions: Vec::new(),
            }
        } else {
            return Err(build_mismatch(
                section,
                canonical,
                &normalized,
                expected_hash,
                store,
            ));
        }
    } else {
        return Err(build_mismatch(section, canonical, &normalized, "", store));
    };

    warnings.extend(applied.warnings);

    if applied.text == *normalized {
        let hash = payload_hash(input);
        let (count, escalated) = store.record_noop(canonical, hash);
        let msg = if escalated {
            no_change_loop_diagnostic(&section.path, count)
        } else {
            no_change_diagnostic(&section.path)
        };
        return Err(EditError::rejected(Rejection::NoChange, msg));
    }
    store.reset_noop(canonical);

    let new_tag = store.record_edit(canonical, &normalized, &applied.text);
    let mut disk_text = String::with_capacity(bom.len() + applied.text.len());
    disk_text.push_str(bom);
    disk_text.push_str(&restore_line_endings(&applied.text, ending));

    let diff = TextDiff::from_lines(normalized.as_ref(), applied.text.as_str())
        .unified_diff()
        .context_radius(2)
        .header("before", "after")
        .to_string();

    let after_lines: Vec<String> = applied.text.split('\n').map(str::to_owned).collect();
    let center = applied.first_changed_line.unwrap_or(1);
    let lo = center.saturating_sub(2).max(1);
    let hi = (center + 5).min(after_lines.len().max(1) as u32);
    let excerpt_nums: Vec<u32> = (lo..=hi).collect();
    store.record_seen_lines(canonical, &new_tag, &excerpt_nums);
    let mut updated_excerpt = format_hashline_header(&section.path, &new_tag);
    for &n in &excerpt_nums {
        if let Some(line) = after_lines.get((n - 1) as usize) {
            updated_excerpt.push('\n');
            updated_excerpt.push_str(&format_numbered_line(n, line));
        }
    }

    let edits_applied = count_logical_ops(&parsed.edits);

    Ok(HashlineEditOutcome {
        path: section.path.clone(),
        tag: new_tag,
        before_lf: normalized.into_owned(),
        after_lf: applied.text,
        disk_text,
        first_changed_line: applied.first_changed_line,
        edits_applied,
        warnings,
        diff,
        updated_excerpt,
    })
}

fn count_logical_ops(edits: &[Edit]) -> usize {
    let mut op_lines = BTreeSet::new();
    for edit in edits {
        op_lines.insert(edit.line_num());
    }
    op_lines.len().max(usize::from(!edits.is_empty()))
}

fn assert_seen_lines(
    section: &PatchSection,
    canonical: &Location,
    store: &EditStore,
    normalized: &str,
) -> EditResult<()> {
    let Some(snapshot) = store.by_content(canonical, normalized) else {
        return Ok(());
    };
    let Some(seen) = snapshot.seen_lines else {
        return Ok(());
    };
    if seen.is_empty() {
        return Ok(());
    }
    let anchors = section.collect_anchor_lines()?;
    let unseen: Vec<u32> = anchors
        .iter()
        .copied()
        .filter(|line| !seen.contains(line))
        .collect();
    if unseen.is_empty() {
        return Ok(());
    }
    let file_lines: Vec<String> = normalized.split('\n').map(str::to_owned).collect();
    let context_nums = anchored_context_lines(&unseen, file_lines.len());
    let rows = format_context_rows(&context_nums, &unseen, &file_lines);
    let revealed: Vec<u32> = context_nums.into_iter().collect();
    store.record_seen_lines_for_content(canonical, normalized, revealed);
    Err(EditError::rejected(
        Rejection::UnseenLines,
        unseen_lines_message(
            &section.path,
            &unseen,
            &file_hash(normalized),
            &rows,
            None,
            false,
        ),
    ))
}

fn build_mismatch(
    section: &PatchSection,
    canonical: &Location,
    normalized: &str,
    expected: &str,
    store: &EditStore,
) -> EditError {
    let actual = file_hash(normalized);
    let file_lines: Vec<String> = normalized.split('\n').map(str::to_owned).collect();
    let authored_anchors = section.collect_anchor_lines().unwrap_or_default();
    let previous = store.by_hash(canonical, expected);
    let mut anchor_lines = Vec::new();
    let mut moved_anchors = Vec::new();
    let mut changed_anchors = Vec::new();
    let mut removed_anchors = Vec::new();
    let mut withheld = BTreeSet::new();
    match &previous {
        Some(previous) => {
            let relocated = relocate_lines(&previous.text, normalized, &authored_anchors);
            for (&old, relocation) in authored_anchors.iter().zip(relocated) {
                match relocation {
                    Relocation::Exact(new) => {
                        anchor_lines.push(new);
                        if new != old {
                            moved_anchors.push((old, new));
                            withheld.insert(old);
                        }
                    }
                    Relocation::Changed(near) => {
                        changed_anchors.push((old, near));
                        if near != old {
                            withheld.insert(old);
                        }
                    }
                    Relocation::Removed(near) => {
                        removed_anchors.push((old, near));
                        withheld.insert(old);
                    }
                }
            }
            anchor_lines.sort_unstable();
            anchor_lines.dedup();
            for line in &anchor_lines {
                withheld.remove(line);
            }
        }
        None => anchor_lines = authored_anchors,
    }
    let mut tag_origin_paths: Vec<String> = store
        .paths_with_hash(expected)
        .into_iter()
        .filter(|path| path != canonical)
        .map(|path| path.display().into_owned())
        .collect();
    tag_origin_paths.sort();
    tag_origin_paths.dedup();
    let hash_recognized = previous.is_some()
        || (tag_origin_paths.is_empty() && store.issued_hash(canonical, expected));
    let ctx_lines: Vec<u32> = mismatch_context_lines(
        &anchor_lines,
        changed_anchors.iter().chain(&removed_anchors),
        file_lines.len(),
    )
    .difference(&withheld)
    .copied()
    .collect();
    store.record(canonical, normalized, Some(&ctx_lines));
    mismatch_error(&MismatchDetails {
        path: Some(section.path.clone()),
        expected_file_hash: expected.to_owned(),
        actual_file_hash: actual,
        file_lines,
        anchor_lines,
        moved_anchors,
        changed_anchors,
        removed_anchors,
        hash_recognized,
        anchors_relocated: previous.is_some(),
        tag_origin_paths,
    })
}
