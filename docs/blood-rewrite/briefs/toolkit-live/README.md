# Live Toolkit bindings

Base `48424b07`. Read [AGENTS.md](../../../../AGENTS.md) and the
[shared worker guidance](../README.md). The parent owns transport wiring,
entry points, migrations, package configuration, and headless Iroh
acceptance. Coordinate compilation in the shared checkout. Use fake ACP,
disposable Git and SQLite data, and the pinned Forge environment.

| Lane | Contract |
| --- | --- |
| Bash confinement | [bash-confinement.md](bash-confinement.md) |
| Bash output | [bash-output.md](bash-output.md) |
| Live approvals | [approvals.md](approvals.md) |
| CodeDB scanner | [codedb.md](codedb.md) |

Confinement and admission gate Bash dispatch. Saved output receives the
same verified directory identity and never derives authority from an output
ID. The parent will verify the first admitted and denied operations through
fake ACP, then check durable receipts and tool scope after restarting Iroh.

The `ba.py translate --rustc` run for Bash output used
`.scratch/blood-rewrite/toolkit-live/bash_output_id.rs`, extracted from
`48424b07`. It translated one function with zero blocked functions and no
diagnostics. The report and `port.blood` are in the adjacent `bash-output-id/`
directory. The in-place validator is in `bash_output_rules.blood`. The other
lanes use the existing Blood service boundaries because their Rust slices
mainly compose asynchronous process, descriptor, and transaction APIs.
