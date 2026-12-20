//! v1 block-op rejection stub (AST-backed `PUT N*:` / `CUT N*` is deferred to v2).

use std::borrow::Cow;

use super::types::{BlockResolution, BlockSpan, Edit};
use crate::error::EditError;

pub fn has_block_edit(edits: &[Edit]) -> bool {
    edits.iter().any(|edit| matches!(edit, Edit::Block { .. }))
}

pub fn resolve_block_edits<'e>(
    edits: &'e [Edit],
    _file_lines: &[&str],
    _path: Option<&str>,
) -> Result<(Cow<'e, [Edit]>, Vec<BlockResolution>), EditError> {
    if has_block_edit(edits) {
        return Err(EditError::apply(
            "Block syntax ops (PUT N*:, PUT >N*:, CUT N*) are not supported in v1. Use explicit line ranges like PUT N.=M:, PUT <N:, PUT >N:, or CUT N.=M instead.",
        ));
    }
    Ok((Cow::Borrowed(edits), Vec::new()))
}

pub fn native_block_resolver(_path: &str, _text: &str, _line: u32) -> Option<BlockSpan> {
    None
}
