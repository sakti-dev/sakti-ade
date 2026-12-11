# 0007 Native Rust Client, Host, and Runner

**Accepted** on 2026-12-11.

Use one Rust Cargo workspace with a Native Shell Client and a standalone Rust Host. Linux is the first Client target, with a shared Rust root for Android. A separate Host process lets work continue while a Client closes or reconnects. The Host owns persistent state and can execute locally. A future Runner process places execution on additional repository machines while reporting results to the Host.

Build the remote path first with one Runner and one registered repository. Validate a harness turn, worktree operation, checks, and Client reconnect before distributing one Mission across machines. Android can reach the same Host through the authenticated remote Client protocol when available.

See the [process overview](../architecture/overview.md) and [data design](../architecture/data.md). The original proposal is in `old:docs/adr/0007-rust-desktop-host-and-daemon.md`.
