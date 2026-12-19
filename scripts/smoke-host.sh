#!/bin/sh
set -eu

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

CDPATH='' cd "$(dirname "$0")/.."
# An explicitly set override (even an empty one) must never fall back to Cargo.
if [ "${SAKTI_SMOKE_HOST_BIN+x}" = x ]; then
    host_binary=$SAKTI_SMOKE_HOST_BIN
    case "$host_binary" in
        /*) ;;
        *) fail "SAKTI_SMOKE_HOST_BIN must be an absolute path" ;;
    esac
    [ -f "$host_binary" ] && [ -x "$host_binary" ] ||
        fail "SAKTI_SMOKE_HOST_BIN is not an executable file: $host_binary"
else
    cargo build --locked -p sakti-host -p sakti-codemode-helper
    cargo_metadata=$(cargo metadata --locked --no-deps --format-version 1)
    target_directory=$(printf '%s\n' "$cargo_metadata" | jq -er '.target_directory')
    host_binary="$target_directory/debug/sakti-host"
fi

smoke_directory=$(mktemp -d)
host_log="$smoke_directory/host.ndjson"
host_stdout="$smoke_directory/host.stdout"
response_file="$smoke_directory/health.json"
host_pid=

cleanup() {
    status=$?
    trap - 0
    if [ -n "$host_pid" ]; then
        kill -KILL "$host_pid" 2>/dev/null || :
        wait "$host_pid" 2>/dev/null || :
    fi
    if [ "$status" -ne 0 ]; then
        for output in "$host_log" "$host_stdout"; do
            if [ -s "$output" ]; then
                tail -c 65536 "$output" >&2
            fi
        done
    fi
    rm -rf -- "$smoke_directory"
    exit "$status"
}

trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM

if [ "${SAKTI_SMOKE_PRODUCTION:-0}" = 1 ]; then
    export HOME="$smoke_directory/home" XDG_DATA_HOME="$smoke_directory/xdg-data"
    mkdir -- "$HOME"
    unset SAKTI_HOST_DATA_DIR
else
    export SAKTI_HOST_DATA_DIR="$smoke_directory/data"
fi
SAKTI_HOST_ADDR=127.0.0.1:0 RUST_LOG=info,sakti_host::logging=debug \
    "$host_binary" >"$host_stdout" 2>"$host_log" &
host_pid=$!

remaining=10
while :; do
    kill -0 "$host_pid" 2>/dev/null || fail "Host exited before reporting its listen address"
    if bound_address=$(head -c 65536 "$host_log" 2>/dev/null | jq -ner '
        first(inputs
            | select(.fields.event == "host_started")
            | .fields.address
            | select(type == "string" and test("^127[.]0[.]0[.]1:[1-9][0-9]{0,4}\\z"))
            | select((split(":")[1] | tonumber) <= 65535)) // false
    ' 2>/dev/null); then
        break
    fi
    [ "$remaining" -gt 0 ] || fail "Timed out waiting for Host startup"
    sleep 1
    remaining=$((remaining - 1))
done

health_status=$(curl --max-time 2 --noproxy 127.0.0.1 -fsS \
    --output "$response_file" --write-out '%{http_code}' \
    "http://$bound_address/v1/health")
[ "$health_status" = 200 ] || fail "Expected HTTP 200 from /v1/health, got $health_status"
jq -es 'length == 1 and .[0] == {"protocol_version": 1, "status": "ok"}' \
    "$response_file" >/dev/null || fail "Unexpected JSON from /v1/health"

missing_status=$(curl --max-time 2 --noproxy 127.0.0.1 -sS \
    --output /dev/null --write-out '%{http_code}' \
    "http://$bound_address/v1/private-path-marker?private-query-marker=1")
[ "$missing_status" = 404 ] || fail "Expected HTTP 404 from /v1/missing, got $missing_status"

invalid_status=$(curl --max-time 2 --noproxy 127.0.0.1 -sS \
    --output /dev/null --write-out '%{http_code}' \
    -H 'Content-Type: application/json' -H 'X-Smoke: private-header-marker' \
    --data '{"text":"private-body-marker"}' "http://$bound_address/v1/plan/turns")
[ "$invalid_status" = 400 ] || fail "Expected HTTP 400 for malformed Plan submission, got $invalid_status"

kill -TERM "$host_pid"
remaining=10
while kill -0 "$host_pid" 2>/dev/null; do
    [ "$remaining" -gt 0 ] || fail "Timed out waiting for Host shutdown"
    sleep 1
    remaining=$((remaining - 1))
done
if wait "$host_pid"; then
    host_pid=
else
    host_pid=
    fail "Host exited unsuccessfully after SIGTERM"
fi

jq -es '
    all(.[]; type == "object" and has("timestamp") and has("level") and has("target")) and
    any(.[]; .fields.event == "http_request_finished" and .fields.status == 200
        and .fields.route == "/v1/health" and (.fields.http_request_id | type == "string")) and
    any(.[]; .fields.event == "http_request_finished" and .fields.status == 404
        and .fields.route == "unmatched") and
    any(.[]; .fields.event == "http_request_finished" and .fields.status == 400
        and .fields.route == "/v1/plan/turns" and .level == "WARN") and
    any(.[]; .fields.event == "host_stopped")
' "$host_log" >/dev/null || fail "Missing structured Host or HTTP log events"
if grep -q 'private-.*-marker' "$host_log"; then
    fail "The Host logged raw request data"
fi

if [ "${SAKTI_SMOKE_PRODUCTION:-0}" = 1 ]; then
    [ -s "$HOME/.sakti/host/host.sqlite3" ] || fail "Missing production Host database"
    cmp "$host_log" "$HOME/.sakti/logs/host.ndjson" || fail "Missing production Host log events"
    [ ! -e "$XDG_DATA_HOME" ] || fail "The production Host wrote to XDG data"
fi

if SAKTI_HOST_ADDR=invalid RUST_LOG=info "$host_binary" >"$host_stdout" 2>"$host_log"; then
    fail "Host accepted an invalid listen address"
fi
jq -es 'any(.[]; .fields.event == "host_failed" and .level == "ERROR")' "$host_log" >/dev/null ||
    fail "Missing structured fatal startup event"

printf '%s\n' "Host smoke passed at $bound_address"
