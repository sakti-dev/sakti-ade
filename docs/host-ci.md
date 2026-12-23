# Linux Host CI

[Host CI](../.github/workflows/host-ci.yml) runs on pull requests, pushes to
`main` and manual dispatches. Each job checks out the same event SHA (the merge
commit for a normal PR) on a fresh Ubuntu 24.04 x86_64 runner.

1. **Checks** runs formatting, Clippy with warnings denied, the locked workspace
   suite, Reylo schema and generated query checks, and all three smoke scripts. This includes `host_db_migrations`,
   `single_project_mission_lifecycle`, `two_project_mission_lifecycle` and
   deterministic Worker recovery. No ignored provider suites, login or API keys.
2. **Release** builds only after checks pass. It packages Cargo's optimized
   executable, verifies the checksum and executable mode, compares the extracted
   bytes with Cargo's output, restores the runtime into an empty store and
   smoke-tests the extracted Host before uploading.
3. **Downloaded** retrieves that exact artifact ID on another runner. It uses
   the same verification path without entering a build shell or invoking Cargo.
   Wait for **all three** jobs to pass before using the artifact.

## Reproduce from the repository root

Use a native x86_64 Linux machine with Nix (`nix-command` and `flakes` enabled),
a normal `/nix/store`, Git and an executable `/tmp`. Use the Cargo shell, not
Forge or NSH. The flake pins the toolchain; Cargo enforces the workspace Rust
minimum. Run outside the default shell, without provider configuration or
inherited `CARGO`, `CARGO_BUILD_TARGET` or `SAKTI_SMOKE_HOST_BIN` overrides.

```sh
nix develop .#cargo --no-update-lock-file -c cargo-fmt fmt --all -- --check
nix develop .#cargo --no-update-lock-file -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
nix develop .#cargo --no-update-lock-file -c cargo test --locked --workspace
nix develop .#cargo --no-update-lock-file -c scripts/smoke-host.sh
nix develop .#cargo --no-update-lock-file -c scripts/smoke-plan.sh
nix develop .#cargo --no-update-lock-file -c scripts/smoke-services.sh
nix develop .#cargo --no-update-lock-file -c scripts/check-host-release.sh build "$PWD/dist/host"
scripts/check-host-release.sh verify "$PWD/dist/host"
```

The build helper uses locked Cargo release compilation with JSON artifact
reporting and strips debug information from the Host executable. For a direct
check after building in the default target:

```sh
nix develop .#cargo --no-update-lock-file -c env SAKTI_SMOKE_HOST_BIN="$PWD/target/release/sakti-host" scripts/smoke-host.sh
```

With no override, Host smoke builds the debug Host and uses Cargo metadata.
A set override must be an absolute executable file, including in packaged
smoke. Empty, relative and missing paths fail without touching Cargo. Both
paths use fresh data, a bounded `host_started` lookup on `127.0.0.1:0`, exact
health JSON, a missing-route 404 and a clean SIGTERM exit.

## Download, verify and run

In **Actions → Host CI → successful run → Artifacts**, download
`sakti-host-x86_64-linux-<commit>-<attempt>` and unzip it. Use a trusted run:
the checksum detects corruption, not a malicious build. The inner tarball
preserves the executable bit. Run these commands from the unzipped directory:

```sh
set -eu
archive=sakti-host-x86_64-unknown-linux-gnu.tar.gz
sha256sum --check --strict "$archive.sha256"
app=$(mktemp -d /tmp/sakti-host.XXXXXXXX)
tar -xzf "$archive" -C "$app"
cat "$app/build-info.txt"  # check the commit, workspace version, target, toolchain and lock hashes
nix copy --offline --all --from "file://$app/nix-cache"
data=$(mktemp -d)
env -u LD_LIBRARY_PATH -u LD_PRELOAD SAKTI_HOST_ADDR=127.0.0.1:0 SAKTI_HOST_DATA_DIR="$data" "$app/sakti-host"
```

Read the address in the startup event on stderr. Stop with Ctrl+C. This uses
temporary data; use your own persistent data directory for regular work.

The binary is **not static**. Its loader and shared libraries use absolute
Nix store paths. The included [file cache](https://nix.dev/manual/nix/2.36/command-ref/new-cli/nix3-copy)
contains the signed closure of the ELF interpreter, RPATH/RUNPATH entries and
resolved libraries. The release job fetches the signed runtime from the official
Nix cache and checks that its NAR hashes match the build machine's closure.
`runtime-paths.txt` lists the closure. Import it with Nix
2.36 (as in CI) and the standard cache trust keys. Never disable signature
checks. Keep the archive to restore paths removed by Nix garbage collection.
No Rust toolchain, developer profile or source checkout is required to launch.

For the full download check, use the repository at the recorded SHA and run
`scripts/check-host-release.sh verify /absolute/path/to/unzipped-artifact`.
This also needs Bash, Git, GNU tar/gzip and coreutils, readelf, awk, sed, curl
and jq. It rechecks the exact checksum file, commit, target, runtime paths and
the extracted Host. A corrupted or mismatched archive must fail.

## Runner requirements and diagnostics

CI uses a fresh home, short temporary paths and a private nondefault Cargo
target. It disables incremental output and dev/test debug symbols to conserve
disk and uses two test threads to limit concurrent Host processes. Keep Python 3.11+, Node (Pi fixture),
Git worktrees, procfs, loopback, Unix sockets and executable temporary files
available. Check the Linux kernel and process restrictions for CodeDB failures
(Landlock ABI 3+, openat2, seccomp). Fix the environment, not the assertions.

The job log shows setup failures. After commands start, failure artifacts
`host-checks-logs-<attempt>`, `host-release-logs-<attempt>` or
`host-download-logs-<attempt>` contain only named command logs. Artifacts
request seven days of retention. No home, checkout, Cargo target, Host data,
provider profile or shared build cache is uploaded.

Repository permissions are read-only. No publishing, deployment or tagging.
The workflow pins full commits for [checkout v7.0.1](https://github.com/actions/checkout/releases/tag/v7.0.1),
[install-nix-action v32.1.0](https://github.com/cachix/install-nix-action/releases/tag/v32.1.0),
[upload-artifact v7.0.2](https://github.com/actions/upload-artifact/releases/tag/v7.0.2)
and [download-artifact v8.0.2](https://github.com/actions/download-artifact/releases/tag/v8.0.2).
The [pinned installer](https://github.com/cachix/install-nix-action/blob/382a9ed9481c7c1f94f68b72ef105b3417c73877/install-nix.sh#L95-L105)
selects Nix 2.36.0 and checks the installer SHA-256. The runner is not added
to Nix trusted users. When upgrading, verify upstream commits, installer hash
and artifact inputs. Update every occurrence together.
