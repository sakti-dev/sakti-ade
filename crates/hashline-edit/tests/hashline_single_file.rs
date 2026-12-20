//! Integration tests for single-file anchored `read` + `hashline_edit` v1 contract.
//!
//! Upstream test manifest (from `/tmp/oh-my-pi/crates/edit` @ `d2bc257862`):
//! - Ported verbatim: all 52 tests in `tests/hashline_parse.rs`, all 28 `store::tests`,
//!   all 8 `text::tests`, all 6 `messages::tests`, all 5 `recovery::tests`, and `error::tests`.
//! - Intentionally omitted until v2 (deferred AST/register/notebook/streaming features):
//!   - `omp-ast` tree-sitter block resolution (`PUT N*:`, `CUT N*`) and syntax-oracle parse checks.
//!   - Cross-call named `@register` clipboard ops and multi-file sections.
//!   - Notebook (`.ipynb`) cell editing and streaming preview deltas.

use std::path::PathBuf;

use sakti_hashline_edit::{
    EditError, EditStore, Location, Rejection, apply_single_file_edit, file_hash,
    format_anchored_read, peek_single_section_path,
};

fn loc(p: &str) -> Location {
    Location::Disk(PathBuf::from(p))
}

#[test]
fn anchored_read_and_single_file_edit_chain_with_crlf_and_bom() {
    let store = EditStore::new();
    let canonical = loc("/repo/src/lib.rs");
    let disk = "\u{feff}fn one() {}\r\nfn two() {}\r\nfn three() {}\r\n";

    let (tag, view) = format_anchored_read(
        "src/lib.rs",
        disk,
        &[(1, "fn one() {}"), (2, "fn two() {}"), (3, "fn three() {}")],
        &store,
        &canonical,
    );
    assert_eq!(tag.len(), 4);
    assert_eq!(
        view,
        format!("[src/lib.rs#{tag}]\n1:fn one() {{}}\n2:fn two() {{}}\n3:fn three() {{}}")
    );

    let patch1 = format!("[src/lib.rs#{tag}]\nPUT 2.=2:\n+fn two_updated() {{}}");
    assert_eq!(peek_single_section_path(&patch1).unwrap(), "src/lib.rs");
    let out1 = apply_single_file_edit(&patch1, &canonical, disk, &store, true).unwrap();
    assert_eq!(out1.first_changed_line, Some(2));
    assert_eq!(out1.edits_applied, 1);
    assert_eq!(
        out1.disk_text,
        "\u{feff}fn one() {}\r\nfn two_updated() {}\r\nfn three() {}\r\n"
    );
    assert!(out1.diff.contains("-fn two() {}"));
    assert!(out1.diff.contains("+fn two_updated() {}"));
    assert!(
        out1.updated_excerpt
            .starts_with(&format!("[src/lib.rs#{}]", out1.tag))
    );

    // Chain a second edit using the returned tag (gap insert + cut).
    let patch2 = format!("[src/lib.rs#{}]\nPUT <1:\n+// header\nCUT 3.=3", out1.tag);
    let out2 = apply_single_file_edit(&patch2, &canonical, &out1.disk_text, &store, true).unwrap();
    assert_eq!(
        out2.disk_text,
        "\u{feff}// header\r\nfn one() {}\r\nfn two_updated() {}\r\n"
    );
}

#[test]
fn gap_inserts_bof_eof_before_and_after() {
    let store = EditStore::new();
    let canonical = loc("/repo/a.txt");
    let disk = "alpha\nbeta\ngamma\n";
    let (tag, _) = format_anchored_read(
        "a.txt",
        disk,
        &[(1, "alpha"), (2, "beta"), (3, "gamma")],
        &store,
        &canonical,
    );

    let patch = format!(
        "[a.txt#{tag}]\nPUT <1:\n+top\nPUT >1:\n+after_alpha\nPUT <3:\n+before_gamma\nPUT >$:\n+bottom"
    );
    let out = apply_single_file_edit(&patch, &canonical, disk, &store, true).unwrap();
    assert_eq!(
        out.after_lf,
        "top\nalpha\nafter_alpha\nbeta\nbefore_gamma\ngamma\nbottom\n"
    );
}

#[test]
fn literal_plus_and_minus_payload_escaping() {
    let store = EditStore::new();
    let canonical = loc("/repo/notes.md");
    let disk = "line1\nline2\n";
    let (tag, _) = format_anchored_read(
        "notes.md",
        disk,
        &[(1, "line1"), (2, "line2")],
        &store,
        &canonical,
    );
    let patch = format!("[notes.md#{tag}]\nPUT 1.=1:\n++literal plus\n+-literal minus");
    let out = apply_single_file_edit(&patch, &canonical, disk, &store, true).unwrap();
    assert_eq!(out.after_lf, "+literal plus\n-literal minus\nline2\n");
}

#[test]
fn stale_tag_rejects_with_fresh_tag_and_context_when_target_changed() {
    let store = EditStore::new();
    let canonical = loc("/repo/app.rs");
    let before = "fn a() {\n    old_call();\n}\n";
    let (old_tag, _) = format_anchored_read(
        "app.rs",
        before,
        &[(1, "fn a() {"), (2, "    old_call();"), (3, "}")],
        &store,
        &canonical,
    );

    let modified_externally = "fn a() {\n    completely_different();\n}\n";
    let new_tag = file_hash(modified_externally);
    assert_ne!(old_tag, new_tag);

    let patch = format!("[app.rs#{old_tag}]\nPUT 2.=2:\n+    updated_call();");
    let err =
        apply_single_file_edit(&patch, &canonical, modified_externally, &store, true).unwrap_err();
    match &err {
        EditError::Rejected {
            reason: Rejection::StaleTag,
            message,
        } => {
            assert!(
                message.contains(&new_tag),
                "missing fresh tag in: {message}"
            );
            assert!(
                message.contains("2:    completely_different();"),
                "missing current context row in: {message}"
            );
        }
        other => panic!("expected StaleTag rejection, got {other:?}"),
    }
}

#[test]
fn unseen_lines_rejected_with_revealed_rows_then_accepted_on_retry() {
    let store = EditStore::new();
    let canonical = loc("/repo/big.rs");
    let disk = "l1\nl2\nl3\nl4\nl5\nl6\n";
    let (tag, _) =
        format_anchored_read("big.rs", disk, &[(1, "l1"), (2, "l2")], &store, &canonical);

    let patch = format!("[big.rs#{tag}]\nPUT 5.=5:\n+FIVE");
    let err = apply_single_file_edit(&patch, &canonical, disk, &store, true).unwrap_err();
    assert!(matches!(
        err,
        EditError::Rejected {
            reason: Rejection::UnseenLines,
            ..
        }
    ));
    assert!(err.to_string().contains("5:l5"));

    // After the error revealed line 5, retrying succeeds!
    let out = apply_single_file_edit(&patch, &canonical, disk, &store, true).unwrap();
    assert_eq!(out.after_lf, "l1\nl2\nl3\nl4\nFIVE\nl6\n");
}

#[test]
fn noop_edit_escalates_on_third_identical_attempt() {
    let store = EditStore::new();
    let canonical = loc("/repo/same.rs");
    let disk = "hello\nworld\n";
    let (tag, _) = format_anchored_read(
        "same.rs",
        disk,
        &[(1, "hello"), (2, "world")],
        &store,
        &canonical,
    );
    let patch = format!("[same.rs#{tag}]\nPUT 1.=1:\n+hello");

    for attempt in 1..=3 {
        let err = apply_single_file_edit(&patch, &canonical, disk, &store, true).unwrap_err();
        assert!(matches!(
            err,
            EditError::Rejected {
                reason: Rejection::NoChange,
                ..
            }
        ));
        if attempt < 3 {
            assert!(!err.to_string().starts_with("STOP."));
        } else {
            assert!(err.to_string().starts_with("STOP."));
        }
    }
}

#[test]
fn v1_rejects_block_ops_clipboard_registers_file_ops_and_multi_file() {
    let store = EditStore::new();
    let canonical = loc("/repo/a.rs");
    let disk = "fn f() {\n    1\n}\n";
    let (tag, _) = format_anchored_read(
        "a.rs",
        disk,
        &[(1, "fn f() {"), (2, "    1"), (3, "}")],
        &store,
        &canonical,
    );

    let block_err = apply_single_file_edit(
        &format!("[a.rs#{tag}]\nPUT 1*:\n+fn g() {{}}"),
        &canonical,
        disk,
        &store,
        true,
    )
    .unwrap_err();
    assert!(
        block_err.to_string().contains("PUT N.=M:"),
        "expected range guidance, got: {block_err}"
    );

    let multi_err = apply_single_file_edit(
        &format!("[a.rs#{tag}]\nPUT 1.=1:\n+x\n[b.rs#{tag}]\nPUT 1.=1:\n+y"),
        &canonical,
        disk,
        &store,
        true,
    )
    .unwrap_err();
    assert!(multi_err.to_string().contains("single file section"));

    let rem_err = apply_single_file_edit(
        &format!("[a.rs#{tag}]\nREM"),
        &canonical,
        disk,
        &store,
        true,
    )
    .unwrap_err();
    assert!(rem_err.to_string().contains("REM/MV"));

    let clip_err = apply_single_file_edit(
        &format!("[a.rs#{tag}]\nCUT 1.=1 @saved\nPUT >3 @saved"),
        &canonical,
        disk,
        &store,
        true,
    )
    .unwrap_err();
    assert!(clip_err.to_string().contains("Clipboard"));
}
