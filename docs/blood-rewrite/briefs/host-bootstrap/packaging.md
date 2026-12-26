# Package the local Blood Host

| Artifact | What to use |
| --- | --- |
| [Shared interface](README.md) | Wrapper and CLI entry contract. |
| `flake.nix` and `nix/package.nix` | Existing pinned inputs and Rust packaging patterns. |
| `apps/host-blood/package.lock` | Blood package pins and bsqlite source. |
| `apps/host-blood/psychoscript-helper/build.sh` | Pinned Psychoscript source and helper staging procedure. |

Own Nix packaging and helper build staging support. Add
`nix build .#sakti-host-blood` for the supported Linux architecture.
Output `bin/sakti-host-blood` and a client/probe binary, the Blood shared
library and the Psychoscript helper. Wrapper passes the store library to
`sakti-iroh-spike LIB --serve "$@"` and exports a pinned helper path.
Use fixed-output/pinned sources for bsqlite and Psychoscript and an
offline sandboxed build stage. Preserve existing output names and dev
helper workflow. Include the Rust migration inputs in the Iroh binary
derivation. Keep Rust local tests/builds on Forge per AGENTS.md and use
existing Nix packaging infrastructure for the Nix derivation. Parent
owns acceptance and host runtime wiring. First run flake evaluation,
then build the smallest affected derivation and inspect installed paths.
