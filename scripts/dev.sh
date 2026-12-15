#!/bin/sh
set -eu

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

CDPATH='' cd "$(dirname "$0")/.."
repo_root=$(pwd)
if [ "${SAKTI_IN_DEV_SHELL:-}" != 1 ]; then
    exec nix develop -c env SAKTI_IN_DEV_SHELL=1 "$repo_root/scripts/dev.sh" "$@"
fi
unset SAKTI_IN_DEV_SHELL

nsh_binary=${SAKTI_NSH:-}
if [ -z "$nsh_binary" ]; then
    nsh_binary=$(command -v nsh || :)
    if [ -z "$nsh_binary" ] && [ -x "$repo_root/target/dev-tools/nsh" ]; then
        nsh_binary="$repo_root/target/dev-tools/nsh"
    fi
fi
[ -n "$nsh_binary" ] || fail "Install NSH 0.9.0 on PATH or set SAKTI_NSH to its executable path."
nsh_version=$("$nsh_binary" --version) || fail "Could not run NSH at $nsh_binary"
case "$nsh_version" in
    'nsh 0.9.0'|'nsh 0.9.0 '*) ;;
    *) fail "Expected NSH 0.9.0, found $nsh_version" ;;
esac

case "$#:${1:-}" in
    0:) ;;
    1:--preview-inbox) exec "$nsh_binary" run apps/client/src/domains/mission/inbox/testing/InboxPreview.tsx --target linux ;;
    *) fail "Usage: ./scripts/dev.sh [--preview-inbox]" ;;
esac

host_address=127.0.0.1:47735
host_pid=
client_pid=

cleanup() {
    if [ -n "$client_pid" ]; then
        kill -TERM "$client_pid" 2>/dev/null || :
        wait "$client_pid" 2>/dev/null || :
    fi
    if [ -n "$host_pid" ]; then
        kill -TERM "$host_pid" 2>/dev/null || :
        wait "$host_pid" 2>/dev/null || :
    fi
}

trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM

host_ready() {
    curl --noproxy 127.0.0.1 --max-time 1 -fsS "http://$host_address/v1/health" 2>/dev/null |
        jq -es 'length == 1 and .[0].status == "ok" and .[0].protocol_version == 1' >/dev/null 2>&1
}

if host_ready; then
    printf 'Using Sakti Host at %s\n' "$host_address"
else
    forge build --locked --target-dir target -p sakti-host
    SAKTI_HOST_ADDR="$host_address" "$repo_root/target/debug/sakti-host" &
    host_pid=$!
    remaining=30
    while ! host_ready; do
        kill -0 "$host_pid" 2>/dev/null || fail "Sakti Host exited before it was ready."
        [ "$remaining" -gt 0 ] || fail "Timed out waiting for Sakti Host at $host_address."
        sleep 1
        remaining=$((remaining - 1))
    done
fi

"$nsh_binary" run apps/client --target linux &
client_pid=$!
client_status=0
wait "$client_pid" || client_status=$?
client_pid=
exit "$client_status"
