# Blood Host

See the [port map](../../docs/blood-rewrite/MAP.md) for the rewrite scope
and [progress](../../docs/blood-rewrite/PROGRESS.md) for completed work,
verification, and blockers.

## Iroh transport

From the repository root:

```sh
nix develop -c bash -euc '
  cd apps/host-blood
  blood pkg fetch
  blood check
  blood test
  blood lint
  mkdir -p target
  blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so
'
nix develop -c env CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
  forge build --locked -p sakti-iroh-spike --jobs 2
nix develop -c ./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so
```

The generated C header and shared library live in this app's `target/`
directory. Forge places the Rust probe in the workspace's `target/debug/`.

The smoke binary opens two loopback Iroh endpoints with relays disabled.
Each bidirectional stream carries one request. Rust caps requests at 64 KiB
and responses at 1 MiB, and calls the Blood export with caller-owned buffers. Blood dispatches
the request and writes the response. The probe checks the health response
and the unknown-request response over the same connection.

## Project registry over Iroh

The registry accepts a JSON request per stream. List with
`{"method":"GET","path":"/v1/projects"}`, or register with
`{"method":"POST","path":"/v1/projects","body":{"path":"/absolute/checkout"}}`.
The reply has a numeric `status` and a JSON `body` matching the existing
Host Project contract.

Set `SAKTI_BLOOD_PROJECT_DB` to an absolute path to an isolated SQLite
fixture with the Host's `projects` table. The parity harness lists Projects
from a full Rust Host snapshot and tests registration on separate fixtures
with the original table definition and rows. Blood 0.0.23's SQLite writer
rejects the full Host snapshot on open. The Iroh probe binds to loopback
with relays disabled.

To compare the original Host against the Blood registry after building the
probe and shared library, run this from the repository root with an absolute
path to a Forge-built Rust Host:

```sh
nix develop -c python3 apps/host-blood/tests/projects_parity.py \
  /absolute/path/to/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```
