#!/usr/bin/env bash
# Run "build" in nix develop .#cargo. "verify" only consumes the downloaded bundle.
set -euo pipefail
export LC_ALL=C
cd "$(git rev-parse --show-toplevel)"

fail() { printf '%s\n' "$*" >&2; exit 1; }
[[ $# == 2 && ( $1 == build || $1 == verify ) ]] ||
    fail "Usage: scripts/check-host-release.sh {build|verify} PACKAGE_DIRECTORY"
mode=$1
output=$2
target=x86_64-unknown-linux-gnu
archive="sakti-host-$target.tar.gz"
commit=$(git rev-parse HEAD)
work=$(mktemp -d /tmp/sakti-release.XXXXXXXX)
cleanup() {
    # Imported Nix objects have read-only directories even in a private store.
    if [[ -d $work/empty-store ]]; then
        find "$work/empty-store" -type d -exec chmod u+w {} +
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# The Cargo ELF itself is not a Nix store object. Include the PT_INTERP loader,
# embedded search paths and actual transitive resolutions with no ambient linker
# overrides. Refuse dependencies on the builder's /usr, home or Cargo directory.
runtime_roots() {
    local binary=$1 loader
    loader=$(readelf -lW "$binary" | sed -n 's/.*Requesting program interpreter: \([^]]*\)].*/\1/p')
    [[ $loader == /nix/store/*/ld-linux-x86-64.so.2 ]] ||
        fail "Expected the Nix x86_64 glibc loader, got: $loader"
    printf '%s\n' "$loader" > "$work/dependencies"
    readelf -dW "$binary" | sed -nE '/\((RPATH|RUNPATH)\)/s/.*\[([^]]*)\].*/\1/p' |
        tr ':' '\n' >> "$work/dependencies"
    env -i "$loader" --inhibit-cache --list "$binary" |
        awk '$1 != "linux-vdso.so.1" { print ($2 == "=>" ? $3 : $1) }' >> "$work/dependencies"
    awk -F/ '
        !/^\/nix\/store\/[^/]+\// || /\/\.\.(\/|$)/ {
            print "Non-store runtime path: " $0 > "/dev/stderr"; exit 1
        }
        { print "/nix/store/" $4 }
    ' "$work/dependencies" | sort -u
}

if [[ $mode == build ]]; then
    [[ $(rustc -vV | sed -n 's/^host: //p') == "$target" ]] || fail "Expected native $target"
    metadata=$(cargo metadata --locked --no-deps --format-version 1)
    version=$(jq -er '.packages[] | select(.name == "sakti-host") | .version' <<< "$metadata")
    cargo_target=$(jq -er '.target_directory' <<< "$metadata")
    [[ $work/ != "$(realpath -m "$cargo_target")/"* ]] || fail "Extraction would be inside Cargo target"

    # nix develop adds its synthetic output directory to the linker search
    # path. Drop that entry before linking the distributable binary.
    if [[ -n ${out:-} ]]; then
        export NIX_LDFLAGS=${NIX_LDFLAGS:-}
        NIX_LDFLAGS=${NIX_LDFLAGS#"-rpath $out/lib "}
    fi
    # Consume the optimized artifact reported by this exact Cargo invocation.
    cargo rustc --locked --release -p sakti-host --bin sakti-host --message-format=json \
        -- -C strip=debuginfo > "$work/build.jsonl" || {
        status=$?
        jq -r 'select(.reason == "compiler-message") | .message.rendered // empty' "$work/build.jsonl" |
            tail -c 65536 >&2
        exit "$status"
    }
    binary=$(jq -ser '
        [.[] | select(.reason == "compiler-artifact" and .target.name == "sakti-host"
            and .target.kind == ["bin"] and .profile.opt_level != "0" and .profile.test == false)
            | .executable] | if length == 1 then .[0] else error("Expected one optimized Host") end
    ' "$work/build.jsonl")
    [[ -f $binary && -x $binary && $binary == "$cargo_target/release/sakti-host" ]] ||
        fail "Unexpected native release executable: $binary"

    cargo rustc --locked --release -p sakti-codemode-helper --bin sakti-codemode-helper --message-format=json \
        -- -C strip=debuginfo > "$work/helper-build.jsonl" || {
        status=$?
        jq -r 'select(.reason == "compiler-message") | .message.rendered // empty' "$work/helper-build.jsonl" |
            tail -c 65536 >&2
        exit "$status"
    }
    helper_binary=$(jq -ser '
        [.[] | select(.reason == "compiler-artifact" and .target.name == "sakti-codemode-helper"
            and .target.kind == ["bin"] and .profile.opt_level != "0" and .profile.test == false)
            | .executable] | if length == 1 then .[0] else error("Expected one optimized helper") end
    ' "$work/helper-build.jsonl")
    [[ -f $helper_binary && -x $helper_binary && $helper_binary == "$cargo_target/release/sakti-codemode-helper" ]] ||
        fail "Unexpected native release helper: $helper_binary"

    stage="$work/package"
    mkdir "$stage"
    install -m 0755 "$binary" "$stage/sakti-host"
    install -m 0755 "$helper_binary" "$stage/sakti-codemode-helper"
    {
        printf 'commit=%s\nworkspace_version=%s\ntarget=%s\nprofile=release\n' "$commit" "$version" "$target"
        rustc -vV
        cargo -V
        nix --version
        sha256sum Cargo.lock flake.lock
    } > "$stage/build-info.txt"
    {
        runtime_roots "$stage/sakti-host"
        runtime_roots "$stage/sakti-codemode-helper"
    } | sort -u > "$work/roots"
    mapfile -t roots < "$work/roots"
    nix path-info --recursive "${roots[@]}" | sort -u > "$stage/runtime-paths.txt"
    cache="file://$stage/nix-cache"
    # Obtain the signed archives even when the local store built a path itself.
    # The published closure must contain the same runtime bytes as the build.
    nix copy --from https://cache.nixos.org --to "$cache" "${roots[@]}"
    nar_hashes() {
        nix path-info --json --recursive "$@" "${roots[@]}" |
            jq -er 'to_entries[] | [.key, .value.narHash] | @tsv' | sort
    }
    nar_hashes > "$work/local-hashes"
    nar_hashes --store "$cache" > "$work/cached-hashes"
    cmp "$work/local-hashes" "$work/cached-hashes"
    tar -czf "$work/$archive" -C "$stage" sakti-host sakti-codemode-helper build-info.txt runtime-paths.txt nix-cache
    (cd "$work" && sha256sum "$archive" > "$archive.sha256")
    source_dir=$work
else
    source_dir=$output
fi

# Use the same verification path before upload and after download, on a fresh VM.
(
    cd "$source_dir"
    sha256sum "$archive" | cmp - "$archive.sha256"
    sha256sum --check --strict "$archive.sha256"
)
unpacked="$work/unpacked"
mkdir "$unpacked" "$work/home"
tar -xzf "$source_dir/$archive" -C "$unpacked"
host="$unpacked/sakti-host"
helper="$unpacked/sakti-codemode-helper"
[[ -f $host && ! -L $host && -x $host ]] || fail "Missing extracted Host executable"
[[ -f $helper && ! -L $helper && -x $helper ]] || fail "Missing extracted Code Mode helper executable"
grep -Fx "commit=$commit" "$unpacked/build-info.txt"
grep -Fx "target=$target" "$unpacked/build-info.txt"
cache="file://$unpacked/nix-cache"
if [[ $mode == build ]]; then
    cmp "$binary" "$host"
    cmp "$helper_binary" "$helper"
    # The populated build store must not mask missing or unsigned closure members.
    nix copy --offline --all --from "$cache" --to "$work/empty-store"
    nix store verify --offline --all --store "$work/empty-store" --sigs-needed 1
    nix path-info --offline --all --store "$work/empty-store" | sort -u > "$work/restored"
    cmp "$unpacked/runtime-paths.txt" "$work/restored"
fi

# Restore absolute /nix/store paths exactly as a developer does. No build or
# development shell is needed in verify mode. Never weaken Nix signature checks.
nix copy --offline --all --from "$cache"
{
    runtime_roots "$host"
    runtime_roots "$helper"
} | sort -u > "$work/roots"
mapfile -t roots < "$work/roots"
nix path-info --offline --recursive "${roots[@]}" | sort -u > "$work/resolved"
cmp "$unpacked/runtime-paths.txt" "$work/resolved"
env -i PATH="$PATH" HOME="$work/home" SAKTI_SMOKE_HOST_BIN="$host" \
    SAKTI_SMOKE_PRODUCTION=1 scripts/smoke-host.sh

if [[ $mode == build ]]; then
    mkdir -p "$output"
    install -m 0644 "$work/$archive" "$work/$archive.sha256" "$output/"
    printf 'Verified release: %s/%s\n' "$output" "$archive"
fi
