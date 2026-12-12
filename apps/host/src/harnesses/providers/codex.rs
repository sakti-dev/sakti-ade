use tokio::process::Command;
// Registry bridge only, never invoke the native interactive Codex CLI in its place.
// A read-only filesystem sandbox is not an empty tool set.
pub(super) fn prepare(c: &mut Command) {
    c.env("NO_COLOR", "1");
}
