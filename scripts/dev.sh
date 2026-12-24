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
[ -n "$nsh_binary" ] || fail "Install NSH 0.10.0 on PATH or set SAKTI_NSH to its executable path."
nsh_version=$("$nsh_binary" --version) || fail "Could not run NSH at $nsh_binary"
case "$nsh_version" in
    'nsh 0.10.0'|'nsh 0.10.0 '*) ;;
    *) fail "Expected NSH 0.10.0, found $nsh_version" ;;
esac

production=false
case "$#:${1:-}" in
    0:) ;;
    1:--prod) production=true ;;
    1:--preview-inbox) exec "$nsh_binary" run apps/client/src/domains/mission/inbox/testing/InboxPreview.tsx --target linux ;;
    1:--preview-chat) exec "$nsh_binary" run apps/client/src/domains/chat/testing/TimelinePreview.tsx --target linux ;;
    1:--preview-release)
        preview_data=$(mktemp -d)
        trap 'rm -rf -- "$preview_data"' EXIT
        XDG_DATA_HOME="$preview_data" XDG_STATE_HOME="$preview_data" \
            "$nsh_binary" run apps/client/src/domains/mission/testing/ReleasePreview.tsx --target linux
        exit
        ;;
    *) fail "Usage: ./scripts/dev.sh [--prod | --preview-inbox | --preview-chat | --preview-release]" ;;
esac

host_address=127.0.0.1:47735
case "${XDG_DATA_HOME:-}" in
    /*) dev_data_dir="$XDG_DATA_HOME/sakti-code" ;;
    *) dev_data_dir="${HOME:?Set HOME or an absolute XDG_DATA_HOME}/.local/share/sakti-code" ;;
esac
host_data_dir=${SAKTI_HOST_DATA_DIR-$dev_data_dir}
if "$production"; then
    case "${HOME:-}" in
        /*) production_root="$HOME/.sakti" ;;
        *) fail "Set an absolute HOME before using --prod." ;;
    esac
fi
IFS= read -r dev_launch_id </proc/sys/kernel/random/uuid
host_pid=
client_pid=
host_log_temp=

cleanup() {
    if [ -n "$client_pid" ]; then
        kill -TERM "$client_pid" 2>/dev/null || :
        wait "$client_pid" 2>/dev/null || :
    fi
    if [ -n "$host_pid" ]; then
        kill -TERM "$host_pid" 2>/dev/null || :
        wait "$host_pid" 2>/dev/null || :
    fi
    if [ -n "$host_log_temp" ]; then
        rm -f -- "$host_log_temp"
    fi
}

trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM

host_ready() {
    marker=$(curl --noproxy 127.0.0.1 --max-time 1 -fsS -o /dev/null \
        -w '%header{x-sakti-host-launch}' "http://$host_address/v1/health" 2>/dev/null) &&
        [ "$marker" = "$dev_launch_id" ]
}

stop_previous_host() {
    listeners=$(ss -H -ltnp "sport = :${host_address##*:}") ||
        fail "Could not inspect listeners at $host_address."
    [ -n "$listeners" ] || return 0

    # Only replace a single Sakti listener visible to this user.
    previous_pid=$(printf '%s\n' "$listeners" |
        sed -n 's/.*users:(("sakti-host",pid=\([0-9][0-9]*\),fd=[0-9][0-9]*))$/\1/p')
    case "$previous_pid" in
        ''|*[!0-9]*) fail "Port $host_address is occupied by another process." ;;
    esac
    [ "$(printf '%s\n' "$listeners" | wc -l)" -eq 1 ] ||
        fail "More than one process is listening on port ${host_address##*:}."
    executable=$(readlink "/proc/$previous_pid/exe") || fail "Could not verify the existing Host."
    case "$executable" in
        */target/debug/sakti-host|*/target/debug/sakti-host' (deleted)'|/nix/store/*/bin/sakti-host) ;;
        *) fail "The process at $host_address is not a recognized Sakti Host." ;;
    esac

    # A foreground Sakti launch owns its job group, including the desktop Client.
    targets=$previous_pid
    set -- $(ps -p "$previous_pid" -o ppid=,pgid=)
    if [ "$#" -eq 2 ]; then
        case "$(cat "/proc/$1/comm" 2>/dev/null || :)" in
            dev.sh|sakti)
                if [ "$1" = "$2" ]; then
                    targets=-$1
                else
                    targets="$1 $(ps --ppid "$1" -o pid= || :)"
                fi
                ;;
        esac
    fi
    printf 'Stopping previous Sakti instance at %s…\n' "$host_address"
    # targets contains only process IDs from ps, or a single job group.
    # shellcheck disable=SC2086
    kill -TERM -- $targets 2>/dev/null || :
    # A Ctrl+Z-suspended job cannot process SIGTERM until it resumes.
    # shellcheck disable=SC2086
    kill -CONT -- $targets 2>/dev/null || :
    remaining=30
    while state=$(ps -p "$previous_pid" -o stat=) && [ "${state#Z}" = "$state" ]; do
        [ "$remaining" -gt 0 ] || fail "The previous Sakti Host did not exit after SIGTERM."
        sleep 1
        remaining=$((remaining - 1))
    done
}

start_host() {
    case "${XDG_STATE_HOME:-}" in
        /*) state_dir=$XDG_STATE_HOME ;;
        *) state_dir="${HOME:?Set HOME or an absolute XDG_STATE_HOME}/.local/state" ;;
    esac
    if "$production"; then
        log_dir="$production_root/logs"
    else
        log_dir="$state_dir/sakti-code/dev"
    fi
    (umask 077 && mkdir -p -- "$log_dir" "$state_dir/sakti-code")
    # Both modes share one address, so serialize replacement across both modes and worktrees.
    exec 9>>"$state_dir/sakti-code/dev-launch.lock"
    flock -x 9
    forge build --locked --target-dir target -p sakti-host -p sakti-codemode-helper
    stop_previous_host
    host_log="$log_dir/host.ndjson"
    if "$production"; then
        printf 'Host log: %s\n' "$host_log"
        env -u SAKTI_HOST_DATA_DIR SAKTI_HOST_ADDR="$host_address" \
            SAKTI_HOST_LAUNCH_ID="$dev_launch_id" "$repo_root/target/debug/sakti-host" 9>&- &
    else
        start_development_host
    fi
    host_pid=$!
    remaining=30
    while ! host_ready; do
        kill -0 "$host_pid" 2>/dev/null ||
            fail "Sakti Host exited before it was ready. See $host_log"
        [ "$remaining" -gt 0 ] ||
            fail "Timed out waiting for Sakti Host at $host_address. See $host_log"
        sleep 1
        remaining=$((remaining - 1))
    done
}

start_development_host() {
    previous_log="$log_dir/host.previous.ndjson"
    host_log_temp=$(mktemp "$log_dir/.host.XXXXXXXX")
    if [ -e "$host_log" ] || [ -L "$host_log" ]; then
        mv -fT -- "$host_log" "$previous_log"
    fi
    mv -fT -- "$host_log_temp" "$host_log"
    host_log_temp=
    printf 'Host log: %s\n' "$host_log"
    if [ -f "$previous_log" ]; then
        printf 'Previous Host log: %s\n' "$previous_log"
    fi
    SAKTI_HOST_ADDR="$host_address" SAKTI_HOST_DATA_DIR="$host_data_dir" \
        SAKTI_HOST_LAUNCH_ID="$dev_launch_id" "$repo_root/target/debug/sakti-host" 9>&- 2>>"$host_log" &
}

start_host

if "$production"; then
    client_log="$production_root/logs/client/dev.log"
    (umask 077 && mkdir -p -- "$(dirname "$client_log")" && touch -- "$client_log")
    printf 'Client log: %s\n' "$client_log"
    SAKTI_DEV_CLIENT_DATA_DIR="$production_root/client" bash -c '
        log=$1
        shift
        exec "$@" > >(tee -a -- "$log") 2>&1
    ' bash "$client_log" "$nsh_binary" run apps/client --target linux --verbose 9>&- &
else
    "$nsh_binary" run apps/client --target linux 9>&- &
fi
client_pid=$!
exec 9>&-
client_status=0
wait "$client_pid" || client_status=$?
client_pid=
exit "$client_status"
