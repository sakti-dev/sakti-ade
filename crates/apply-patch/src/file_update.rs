use similar::TextDiff;

use crate::{
    ApplyPatchError, UpdateFileChunk, seek_sequence,
    text_file::{Replacement, SourceFile},
};

#[derive(Debug, Eq, PartialEq)]
pub struct ApplyPatchFileUpdate {
    pub unified_diff: String,
    pub original_content: String,
    pub content: String,
}

/// Computes the new file contents after applying `chunks` to `original_contents`.
pub fn derive_new_contents_from_text(
    path_display: &str,
    original_contents: &str,
    chunks: &[UpdateFileChunk],
) -> Result<String, ApplyPatchError> {
    let mut source_file = SourceFile::parse(original_contents);
    let original_lines = source_file.line_texts();
    let replacements = compute_replacements(&original_lines, path_display, chunks)?;
    source_file.apply_replacements(&replacements);
    Ok(source_file.into_contents())
}

/// Computes both the new file contents and a unified diff with `context` lines.
pub fn unified_diff_from_text(
    path_display: &str,
    original_contents: &str,
    chunks: &[UpdateFileChunk],
    context: usize,
) -> Result<ApplyPatchFileUpdate, ApplyPatchError> {
    let content = derive_new_contents_from_text(path_display, original_contents, chunks)?;
    let text_diff = TextDiff::from_lines(original_contents, &content);
    let unified_diff = text_diff.unified_diff().context_radius(context).to_string();
    Ok(ApplyPatchFileUpdate {
        unified_diff,
        original_content: original_contents.to_owned(),
        content,
    })
}

fn compute_replacements(
    original_lines: &[String],
    path: &str,
    chunks: &[UpdateFileChunk],
) -> Result<Vec<Replacement>, ApplyPatchError> {
    let mut replacements: Vec<Replacement> = Vec::new();
    let mut line_index: usize = 0;

    for chunk in chunks {
        if let Some(ctx_line) = &chunk.change_context {
            if let Some(idx) = seek_sequence::seek_sequence(
                original_lines,
                std::slice::from_ref(ctx_line),
                line_index,
                false,
            ) {
                line_index = idx + 1;
            } else {
                return Err(ApplyPatchError::ComputeReplacements(format!(
                    "Failed to find context '{ctx_line}' in {path}"
                )));
            }
        }

        if chunk.old_lines.is_empty() {
            replacements.push((original_lines.len(), 0, chunk.new_lines.clone()));
            continue;
        }

        let mut pattern: &[String] = &chunk.old_lines;
        let mut found =
            seek_sequence::seek_sequence(original_lines, pattern, line_index, chunk.is_end_of_file);
        let mut new_slice: &[String] = &chunk.new_lines;

        if found.is_none() && pattern.last().is_some_and(String::is_empty) {
            pattern = &pattern[..pattern.len() - 1];
            if new_slice.last().is_some_and(String::is_empty) {
                new_slice = &new_slice[..new_slice.len() - 1];
            }

            found = seek_sequence::seek_sequence(
                original_lines,
                pattern,
                line_index,
                chunk.is_end_of_file,
            );
        }

        if let Some(start_idx) = found {
            let mut old_start = 0;
            let mut new_start = 0;
            for &(old_context, new_context) in &chunk.context_line_indices {
                if old_context >= pattern.len() || new_context >= new_slice.len() {
                    break;
                }
                if old_start != old_context || new_start != new_context {
                    replacements.push((
                        start_idx + old_start,
                        old_context - old_start,
                        new_slice[new_start..new_context].to_vec(),
                    ));
                }
                old_start = old_context + 1;
                new_start = new_context + 1;
            }
            if old_start != pattern.len() || new_start != new_slice.len() {
                replacements.push((
                    start_idx + old_start,
                    pattern.len() - old_start,
                    new_slice[new_start..].to_vec(),
                ));
            }
            line_index = start_idx + pattern.len();
        } else {
            return Err(ApplyPatchError::ComputeReplacements(format!(
                "Failed to find expected lines in {}:\n{}",
                path,
                chunk.old_lines.join("\n"),
            )));
        }
    }

    replacements.sort_by_key(|(index, _, _)| *index);

    Ok(replacements)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hunk, LocalFs, apply_patch, parse_patch};
    use std::fs;
    use tempfile::tempdir;

    fn wrap_patch(body: &str) -> String {
        format!("*** Begin Patch\n{body}\n*** End Patch")
    }

    #[test]
    fn test_unified_diff() {
        let patch = wrap_patch(
            r#"*** Update File: multi.txt
@@
 foo
-bar
+BAR
@@
 baz
-qux
+QUX"#,
        );
        let parsed = parse_patch(&patch).unwrap();
        let chunks = match parsed.hunks.as_slice() {
            [Hunk::UpdateFile { chunks, .. }] => chunks,
            _ => panic!("Expected a single UpdateFile hunk"),
        };
        let diff = unified_diff_from_text("multi.txt", "foo\nbar\nbaz\nqux\n", chunks, 1).unwrap();
        let expected_diff = r#"@@ -1,4 +1,4 @@
 foo
-bar
+BAR
 baz
-qux
+QUX
"#;
        assert_eq!(
            diff,
            ApplyPatchFileUpdate {
                unified_diff: expected_diff.to_string(),
                original_content: "foo\nbar\nbaz\nqux\n".to_string(),
                content: "foo\nBAR\nbaz\nQUX\n".to_string(),
            }
        );
    }

    #[test]
    fn test_unified_diff_first_line_replacement() {
        let patch = wrap_patch(
            r#"*** Update File: first.txt
@@
-foo
+FOO
 bar
"#,
        );
        let parsed = parse_patch(&patch).unwrap();
        let chunks = match parsed.hunks.as_slice() {
            [Hunk::UpdateFile { chunks, .. }] => chunks,
            _ => panic!("Expected a single UpdateFile hunk"),
        };
        let diff = unified_diff_from_text("first.txt", "foo\nbar\nbaz\n", chunks, 1).unwrap();
        assert_eq!(
            diff,
            ApplyPatchFileUpdate {
                unified_diff: "@@ -1,2 +1,2 @@\n-foo\n+FOO\n bar\n".to_string(),
                original_content: "foo\nbar\nbaz\n".to_string(),
                content: "FOO\nbar\nbaz\n".to_string(),
            }
        );
    }

    #[test]
    fn test_unified_diff_last_line_replacement() {
        let patch = wrap_patch(
            r#"*** Update File: last.txt
@@
 foo
 bar
-baz
+BAZ
"#,
        );
        let parsed = parse_patch(&patch).unwrap();
        let chunks = match parsed.hunks.as_slice() {
            [Hunk::UpdateFile { chunks, .. }] => chunks,
            _ => panic!("Expected a single UpdateFile hunk"),
        };
        let diff = unified_diff_from_text("last.txt", "foo\nbar\nbaz\n", chunks, 1).unwrap();
        assert_eq!(
            diff,
            ApplyPatchFileUpdate {
                unified_diff: "@@ -2,2 +2,2 @@\n bar\n-baz\n+BAZ\n".to_string(),
                original_content: "foo\nbar\nbaz\n".to_string(),
                content: "foo\nbar\nBAZ\n".to_string(),
            }
        );
    }

    #[test]
    fn test_unified_diff_insert_at_eof() {
        let patch = wrap_patch(
            r#"*** Update File: insert.txt
@@
+quux
*** End of File
"#,
        );
        let parsed = parse_patch(&patch).unwrap();
        let chunks = match parsed.hunks.as_slice() {
            [Hunk::UpdateFile { chunks, .. }] => chunks,
            _ => panic!("Expected a single UpdateFile hunk"),
        };
        let diff = unified_diff_from_text("insert.txt", "foo\nbar\nbaz\n", chunks, 1).unwrap();
        assert_eq!(
            diff,
            ApplyPatchFileUpdate {
                unified_diff: "@@ -3 +3,2 @@\n baz\n+quux\n".to_string(),
                original_content: "foo\nbar\nbaz\n".to_string(),
                content: "foo\nbar\nbaz\nquux\n".to_string(),
            }
        );
    }

    #[test]
    fn test_unified_diff_interleaved_changes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("interleaved.txt");
        fs::write(&path, "a\nb\nc\nd\ne\nf\n").unwrap();

        let patch = wrap_patch(
            r#"*** Update File: interleaved.txt
@@
 a
-b
+B
@@
 d
-e
+E
@@
 f
+g
*** End of File"#,
        );
        let parsed = parse_patch(&patch).unwrap();
        let chunks = match parsed.hunks.as_slice() {
            [Hunk::UpdateFile { chunks, .. }] => chunks,
            _ => panic!("Expected a single UpdateFile hunk"),
        };
        let diff =
            unified_diff_from_text("interleaved.txt", "a\nb\nc\nd\ne\nf\n", chunks, 1).unwrap();
        assert_eq!(
            diff,
            ApplyPatchFileUpdate {
                unified_diff: "@@ -1,6 +1,7 @@\n a\n-b\n+B\n c\n d\n-e\n+E\n f\n+g\n".to_string(),
                original_content: "a\nb\nc\nd\ne\nf\n".to_string(),
                content: "a\nB\nc\nd\nE\nf\ng\n".to_string(),
            }
        );

        let local_fs = LocalFs::new(dir.path(), false);
        let out = apply_patch(&patch, &local_fs).unwrap();
        assert_eq!(
            out.modified,
            vec![std::path::PathBuf::from("interleaved.txt")]
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "a\nB\nc\nd\nE\nf\ng\n");
    }
}
