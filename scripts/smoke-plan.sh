#!/bin/sh
set -eu

CDPATH='' cd "$(dirname "$0")/.."
repo=$(pwd -P)
cargo build --locked -p sakti-host
target=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.target_directory')
host="$target/debug/sakti-host"
scratch=$(mktemp -d)
data="$scratch/data"
log="$scratch/host.ndjson"
body="$scratch/response.json"
headers="$scratch/headers"
pid=
competitor=
export SAKTI_HOST_DATA_DIR="$data" SAKTI_HOST_ADDR=127.0.0.1:0 RUST_LOG=info
export SAKTI_VIBE_ACP_BIN="$repo/apps/host/tests/fixtures/fake-vibe-acp.sh"

cleanup() {
    code=$?
    trap - 0
    for child in $pid $competitor; do
        kill -KILL "$child" 2>/dev/null || :
        wait "$child" 2>/dev/null || :
    done
    if [ "$code" -ne 0 ]; then
        for file in "$scratch"/*.ndjson "$body"; do
            if [ -s "$file" ]; then cat "$file" >&2; fi
        done
    fi
    rm -rf -- "$scratch"
    exit "$code"
}
fail() { printf '%s\n' "$*" >&2; exit 1; }
trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM

start_host() {
    "$host" >"$scratch/host.stdout" 2>"$log" &
    pid=$!
    tries=100
    while :; do
        kill -0 "$pid" 2>/dev/null || fail "Host exited during startup"
        if bound=$(jq -er '
            select(.fields.event == "host_started") | .fields.address
            | select(test("^127[.]0[.]0[.]1:[1-9][0-9]{0,4}$"))
        ' "$log" 2>/dev/null); then break; fi
        [ "$tries" -gt 0 ] || fail "Host startup timed out"
        tries=$((tries - 1))
        sleep .1
    done
    origin="http://$bound"
}

request() {
    expected=$1
    route=$2
    shift 2
    status=$(curl --max-time 3 --noproxy 127.0.0.1 -sS -D "$headers" -o "$body" \
        -w '%{http_code}' "$@" "$origin$route")
    [ "$status" = "$expected" ] || fail "$route expected $expected, got $status"
    grep -Eiq '^cache-control:[[:space:]]*no-store[[:space:]]*$' "$headers" || fail "Missing no-store"
    grep -Eiq '^content-type:[[:space:]]*application/json' "$headers" || fail "Missing JSON content type"
}

get_plan() { request 200 /v1/plan; }
post_raw() { request "$1" /v1/plan/turns -H 'Content-Type: application/json' --data-binary "$2"; }
post() {
    payload=$(jq -cn --arg id "$2" --arg text "$3" '{request_id:$id,text:$text}')
    post_raw "$1" "$payload"
}
assert_json() { jq -e "$1" "$body" >/dev/null || fail "Expected $1"; }
poll_turn() {
    tries=100
    while :; do
        get_plan
        if jq -e "$1" "$body" >/dev/null; then return; fi
        [ "$tries" -gt 0 ] || fail "Timed out waiting for $1"
        tries=$((tries - 1))
        sleep .1
    done
}
stop_host() {
    action=$1
    kill "-$action" "$pid"
    tries=100
    while kill -0 "$pid" 2>/dev/null; do
        [ "$tries" -gt 0 ] || fail "Host shutdown timed out"
        tries=$((tries - 1))
        sleep .1
    done
    result=0
    wait "$pid" || result=$?
    pid=
    if [ "$action" = TERM ]; then
        [ "$result" -eq 0 ] || fail "Host failed graceful shutdown"
    else
        [ "$result" -ne 0 ] || fail "Host survived forced shutdown"
    fi
}

one=eb03fdb1-9449-4e94-8808-21b6725767ad
two=eb03fdb1-9449-4e94-8808-21b6725767ae
three=eb03fdb1-9449-4e94-8808-21b6725767af
four=eb03fdb1-9449-4e94-8808-21b6725767b0
five=eb03fdb1-9449-4e94-8808-21b6725767b1
six=eb03fdb1-9449-4e94-8808-21b6725767b2

start_host
get_plan
assert_json '. == {"turns":[]}'
post_raw 400 '{invalid'
assert_json '. == {"code":"invalid_request"}'
request 400 /v1/plan/turns -H 'Content-Type: text/plain' --data-binary '{}'
assert_json '. == {"code":"invalid_request"}'
post 400 "$one" '   '
assert_json '. == {"code":"invalid_request"}'
post 400 'not-a-uuid' 'invalid ID'
assert_json '. == {"code":"invalid_request"}'
post 413 "$one" "$(python3 -c 'print("é" * 4097)')"
assert_json '. == {"code":"request_too_large"}'
python3 -c 'print(" " * 65537)' >"$scratch/oversized"
request 413 /v1/plan/turns -H 'Content-Type: application/json' --data-binary "@$scratch/oversized"
assert_json '. == {"code":"request_too_large"}'

post 202 "$one" '  Remember Cedar.  '
assert_json '.status == "running" and .user_text == "  Remember Cedar.  " and .assistant_text == "" and .error_code == null'
post 200 "$one" '  Remember Cedar.  '
assert_json '.status == "running"'
post 409 "$one" 'Different text'
assert_json '. == {"code":"request_id_conflict"}'
post 409 "$two" 'Overlap'
assert_json '. == {"code":"turn_in_progress"}'
poll_turn '.turns[0] | .status == "running" and .assistant_text == "Stored "'
: >"$data/plan-cwd/continue-first"
poll_turn '.turns[0] | .status == "completed" and .assistant_text == "Stored Cedar."'

post 202 "$two" 'Crash this child'
poll_turn '.turns[1] | .status == "failed" and .error_code == "harness_failed" and .assistant_text == "failed partial"'
post 202 "$three" 'Unauthenticated'
poll_turn '.turns[2] | .status == "failed" and .error_code == "harness_auth_required"'
if grep -q 'PRIVATE PROVIDER DETAIL' "$log" "$body"; then fail "Leaked provider detail"; fi

"$host" >"$scratch/competing.stdout" 2>"$scratch/competing.ndjson" &
competitor=$!
tries=100
while kill -0 "$competitor" 2>/dev/null; do
    [ "$tries" -gt 0 ] || fail "A competing Host acquired the same data directory"
    tries=$((tries - 1))
    sleep .1
done
if wait "$competitor"; then fail "Competing Host succeeded"; fi
competitor=
grep -q 'exclusively lock Host data' "$scratch/competing.ndjson" || fail "Expected lock failure"
if grep -q host_started "$scratch/competing.ndjson"; then fail "Competing Host announced startup"; fi

post 202 "$four" 'Graceful interruption'
poll_turn '.turns[3] | .status == "running" and .assistant_text == "graceful partial"'
child=$(cat "$data/plan-cwd/active.pid")
stop_host TERM
if kill -0 "$child" 2>/dev/null; then fail "ACP child survived graceful shutdown"; fi
start_host
get_plan
assert_json '.turns[3] | .status == "interrupted" and .error_code == "host_interrupted" and .assistant_text == "graceful partial"'

post 202 "$five" 'Interrupt this turn'
poll_turn '.turns[4] | .status == "running" and .assistant_text == "unfinished partial"'
stop_host KILL
start_host
get_plan
assert_json '.turns | length == 5 and .[0].status == "completed" and (.[4] | .status == "interrupted" and .error_code == "host_interrupted" and .assistant_text == "unfinished partial")'
post 200 "$five" 'Interrupt this turn'
assert_json '.status == "interrupted"'
post 202 "$six" 'What was the label?'
post 200 "$one" '  Remember Cedar.  '
assert_json '.status == "completed" and .assistant_text == "Stored Cedar."'
poll_turn '.turns | length == 6 and (.[5] | .status == "completed" and .assistant_text == "The label was Cedar.")'

stop_host TERM
printf '%s\n' 'Plan smoke passed'
