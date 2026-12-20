//! v1 no-AST syntax stub (tree-sitter block/syntax validation is deferred to v2).

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSpan {
    pub kind: String,
    pub start_line: u32,
    pub end_line: u32,
}

pub fn has_syntax_oracle(_path: &str) -> bool {
    false
}

pub fn node_chain(_lines: &[&str], _path: &str, _line: u32) -> Vec<NodeSpan> {
    Vec::new()
}

pub fn enclosing_boundaries(_lines: &[&str], _path: &str, _start: u32, _end: u32) -> Vec<u32> {
    Vec::new()
}

pub fn parses_cleanly(_path: Option<&str>, _text: &str) -> bool {
    true
}

pub fn syntax_error_spans(_path: Option<&str>, _text: &str) -> Vec<(u32, u32)> {
    Vec::new()
}
