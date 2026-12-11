# 0007 Native Shell Client, Rust Host, and Runner

**Accepted** on 2026-12-11.

Use a Native Shell TSX Client and a standalone Rust Host in the same repository. Linux is the first Client target, with a shared TSX entry for Android. The Client uses NSH networking and runs its TSX on QuickJS. The Host and protocol crate use the Cargo workspace. Client-specific Rust modules can be added through NSH when needed. A separate Host process lets work continue while a Client closes or reconnects. The Host owns persistent state and can execute locally. A future Runner process places execution on additional repository machines while reporting results to the Host.

Build the remote path first with one Runner and one registered repository. Validate a harness turn, worktree operation, checks, and Client reconnect before distributing one Mission across machines. Android can reach the same Host through the authenticated remote Client protocol when available.

See the [process overview](../architecture/overview.md) and [data design](../architecture/data.md). The original proposal is in `old:docs/adr/0007-rust-desktop-host-and-daemon.md`.
