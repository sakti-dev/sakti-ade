# Workspace scan relative path spelling

Use `scan_path_is_root` and `scan_target` in
`apps/host-blood/src/toolkits/workspace/scan.blood` as the in-place starter.
Compare Rust `relative` and `resolve_read` in
`apps/host/src/toolkits/workspace/paths.rs`. Match ordinary relative scan
spellings such as `./src`, repeated separators and trailing separators where
Rust normalizes them. Keep mount binding, parent traversal and `.git`
refusal, and current link policy. Do not add absolute path access. Verify
the normalized target and stable result path for live and pinned scans.

Own scan path resolution and adjacent tests. Report any Restricted Worker
admission wiring needed to integration. Leave shared write path policy
unchanged. The starter is a direct predicate. Parent runs compilation and
headless E2E. Follow the shared worker guide for Python.
