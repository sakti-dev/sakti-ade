#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
cd "$(dirname -- "${BASH_SOURCE[0]}")/../apps/host"

if [[ $# != 1 || ( $1 != --check && $1 != --write ) ]]; then
    printf 'Usage: scripts/host-queries.sh {--check|--write}\n' >&2
    exit 2
fi
mode=$1
scratch=$(mktemp -d)
declare -a sources=() outputs=() generated=()
cleanup() {
    rm -rf -- "$scratch"
    if (( ${#generated[@]} )); then
        rm -f -- "${generated[@]}"
    fi
}
trap cleanup EXIT
url="sqlite:$scratch/host.sqlite3"
header='// Written by `reylo generate:rust-sqlx`'

while IFS=$'\t' read -r source output; do
    [[ -z $source || $source == \#* ]] && continue
    if [[ ! -d $source || $source != src/* || $output != src/*.rs ]]; then
        printf 'Invalid Reylo query mapping %s -> %s\n' "$source" "$output" >&2
        exit 1
    fi
    sources+=("$source")
    outputs+=("$output")
done < reylo/queries.tsv

if [[ ${#outputs[@]} == 0 ]] ||
    [[ $(printf '%s\n' "${outputs[@]}" | sort | uniq -d) ]]; then
    printf 'Reylo query mapping is empty or contains duplicate outputs\n' >&2
    exit 1
fi

# Collect real outputs before staging any regenerated modules.
grep_status=0
grep -rlF --include='*.rs' "$header" src > "$scratch/generated" || grep_status=$?
if (( grep_status > 1 )); then
    exit "$grep_status"
fi
if [[ $mode == --write ]]; then
    # Allow new outputs. Existing registered outputs must be generated files.
    for output in "${outputs[@]}"; do
        if [[ ! -e $output ]]; then
            printf '%s\n' "$output" >> "$scratch/generated"
        fi
    done
fi
diff -u --label 'Registered Reylo outputs' --label 'Generated Rust files' \
    <(printf '%s\n' "${outputs[@]}" | sort) <(sort "$scratch/generated")

reylo migrate deploy --dry-run --url "$url"
reylo migrate deploy --url "$url"
reylo migrate status --url "$url"

for index in "${!outputs[@]}"; do
    output=${outputs[index]}
    # Reylo resolves Cargo metadata and relative include paths from the output directory.
    staging=$(mktemp -- "$(dirname -- "$output")/.reylo.XXXXXXXX")
    generated+=("$staging")
    printf '%s\n' "$header" > "$staging"
    reylo generate:rust-sqlx "${sources[index]}" --out "$staging" --url "$url"
done

for index in "${!outputs[@]}"; do
    output=${outputs[index]}
    if [[ $mode == --check ]]; then
        diff -u -- "$output" "${generated[index]}"
    elif ! cmp -s -- "$output" "${generated[index]}"; then
        cp -- "${generated[index]}" "$output"
    fi
done
