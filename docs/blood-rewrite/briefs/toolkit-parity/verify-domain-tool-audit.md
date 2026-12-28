# Verify domain tool grants

Audit the Rust Verify grants `verify.commit`, `verify.diff`,
`verify.submit_verdict`, `skill.read`, and `skill.list`. Trace each through
its actual Rust dispatcher and compare the Blood Verify runtime. For each
missing grant, report the exact database and snapshot authority it needs,
whether an existing Blood service can provide it, and what a fake ACP
Iroh acceptance scenario should assert. Keep the audit read-only and
include file and symbol references. Parent handles integration and E2E.

## Integration acceptance

Use the existing Verify fake ACP branch in
`apps/host-blood/tests/plan_to_delivery.py --toolkits`.
Check the live catalog, then call `verify.submit_verdict` before any
evidence and assert the precondition reply. Inspect the pinned API Project
with both `verify.commit` and `verify.diff`. Check the target and candidate
OIDs, the expected change, and refusal of a foreign Project. Submit a
valid verdict and reject a second submission in the same turn. Mark the
provider fixture only after these assertions pass and assert the marker
and persisted review from Iroh. Run a separate text-only provider turn
and check that it produces no accepted passing review.

The evidence lane supplies the pinned Git reads and their byte cost. The
receipt lane supplies typed validation and once-only capture. Integration
owns the per-turn budget, current-review fence, publication, and the
fixture. Keep Verify skill inventory and reply parity open until its
separate headless acceptance passes.
