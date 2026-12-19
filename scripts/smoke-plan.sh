#!/bin/sh
set -eu

CDPATH='' cd "$(dirname "$0")/.."
repo=$(pwd -P)
if [ "${SAKTI_SMOKE_HOST_BIN+x}" = x ]; then
    host=$SAKTI_SMOKE_HOST_BIN
else
    cargo build --locked -p sakti-host -p sakti-codemode-helper
    target=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.target_directory')
    host="$target/debug/sakti-host"
fi
case "$host" in
    /*) ;;
    *) printf '%s\n' "SAKTI_SMOKE_HOST_BIN must be an absolute path" >&2; exit 1 ;;
esac
[ -x "$host" ] && [ -x "${host%/*}/sakti-codemode-helper" ] || {
    printf '%s\n' "Expected executable Host and sibling Code Mode helper" >&2
    exit 1
}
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
assert_json '.turns == [] and (.models.scoped.configuration.agent_id | type == "string") and (.models.unscoped.configuration.agent_id | type == "string")'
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
assert_json 'has("exploration_id") and .exploration_id == null and .status == "running" and .user_text == "  Remember Cedar.  " and .assistant_text == "" and .error_code == null'
post 200 "$one" '  Remember Cedar.  '
assert_json '.status == "running"'
post 409 "$one" 'Different text'
assert_json '. == {"code":"request_id_conflict"}'
post 409 "$two" 'Overlap'
assert_json '. == {"code":"turn_in_progress"}'
poll_turn '.turns[0] | .status == "running" and .assistant_text == "Stored "'
: >"$data/continue-first"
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
child=$(cat "$data/active.pid")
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

# Upgrade a different database with the actual schema at 2a1803e, not an
# approximation created by (or downgraded from) this Host. In particular its
# CHECK constraint predates project_unavailable, and row ordering is durable.
data="$scratch/upgrade-data"
export SAKTI_HOST_DATA_DIR="$data"
mkdir "$data"
legacy=16ecbd21-4b83-41a1-81ac-000000000001
legacy_running=16ecbd21-4b83-41a1-81ac-000000000002
wide=16ecbd21-4b83-41a1-81ac-000000000003
narrow=16ecbd21-4b83-41a1-81ac-000000000004
empty_evidence=16ecbd21-4b83-41a1-81ac-000000000005
plain=16ecbd21-4b83-41a1-81ac-000000000006
unavailable=16ecbd21-4b83-41a1-81ac-000000000007
python3 - "$data/host.sqlite3" "$legacy" "$legacy_running" <<'PY'
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    db.executescript("""
        CREATE TABLE plan_turns (
            sequence INTEGER PRIMARY KEY,
            request_id TEXT NOT NULL UNIQUE,
            status TEXT NOT NULL,
            user_text TEXT NOT NULL,
            assistant_text TEXT NOT NULL DEFAULT '',
            error_code TEXT,
            CHECK (
                (status IN ('running', 'completed') AND error_code IS NULL)
                OR (status = 'interrupted' AND error_code IS NOT NULL AND error_code = 'host_interrupted')
                OR (status = 'failed' AND error_code IS NOT NULL AND error_code IN
                    ('harness_unavailable', 'harness_auth_required', 'harness_failed',
                     'harness_timeout', 'reply_too_large'))
            )
        );
        CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status = 'running';
    """)
    db.executemany("INSERT INTO plan_turns VALUES (?,?,?,?,?,?)",
                   [(1, sys.argv[2], "completed", "Legacy greeting", "Legacy answer", None),
                    (2, sys.argv[3], "running", "Legacy unfinished", "private old partial", None)])
PY

# No network, user Git templates, hooks, or global identity are required.
fixture_git() {
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 git \
        -c user.name='Smoke fixture' -c user.email='fixture@localhost' \
        -c core.hooksPath=/dev/null -c commit.gpgSign=false "$@"
}
mkdir -p "$scratch/repos"
repos=$(CDPATH='' cd "$scratch/repos" && pwd -P)
api="$repos/api"
desktop="$repos/desktop"
third="$repos/third"
fixture_git init -q --template='' "$desktop"
mkdir -p "$desktop/ui"
printf '%s\n' 'DESKTOP-COMMITTED-v1: label reads status.' >"$desktop/ui/render view.ts"
fixture_git -C "$desktop" add -- .
fixture_git -C "$desktop" commit -qm 'Desktop snapshot'
desktop_commit=$(fixture_git -C "$desktop" rev-parse HEAD)

fixture_git init -q --template='' "$api"
mkdir -p "$api/src"
printf '%s\n' 'API-COMMITTED-v1: route returns status.' >"$api/src/route impl.rs"
printf '%s\n' 'SYMLINK-DESTINATION' >"$repos/outside.txt"
ln -s ../outside.txt "$api/outside-link.txt"
printf 'abc\000BINARY-CONTENT' >"$api/binary.txt"
python3 -c 'import sys; sys.stdout.write("OVERSIZE-CONTENT" + "x" * 32768)' >"$api/large.txt"
fixture_git -C "$api" add -- .
fixture_git -C "$api" update-index --add --cacheinfo "160000,$desktop_commit,vendor/module"
fixture_git -C "$api" commit -qm 'API snapshot'
api_v1=$(fixture_git -C "$api" rev-parse HEAD)
fixture_git -C "$api" remote add origin "$repos/unused-upstream"
fixture_git -C "$api" worktree add -q --detach "$repos/linked" HEAD
ln -s "$api" "$repos/alias"
fixture_git clone --quiet --local --no-recurse-submodules "$api" "$third"
fixture_git -C "$third" remote set-url origin "$repos/unused-upstream"
printf '%s\n' 'THIRD-PROJECT-ONLY' >"$third/only-third.txt"
fixture_git -C "$third" add -- only-third.txt
fixture_git -C "$third" commit -qm 'Independent clone'
third_commit=$(fixture_git -C "$third" rev-parse HEAD)

printf '%s\n' 'DIRTY-WORKTREE' >"$api/src/route impl.rs"
printf '%s\n' 'UNTRACKED-CONTENT' >"$api/untracked.txt"

register() {
    request "$1" /v1/projects -H 'Content-Type: application/json' \
        --data-binary "$(jq -cn --arg path "$2" '{path:$path}')"
}
scoped() {
    payload=$(jq -cn --arg id "$2" --arg text "$3" --argjson ids "$4" \
        '{request_id:$id,text:$text,project_ids:$ids}')
    post_raw "$1" "$payload"
}
expect_body() { jq -e "$@" "$body" >/dev/null || fail "Unexpected response: $*"; }

# Call only at a stable checkpoint (terminal, or a held ACP session). Compare
# the entire wire object, including explicit nulls and the saved member names.
check_detail() {
    turn=$(jq -ce . "$body")
    eid=$(jq -er '.exploration_id | select(test("^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"))' "$body")
    request 200 "/v1/explorations/$eid"
    expect_body --argjson turn "$turn" '. == ($turn | {
        exploration_id, request_id, status, findings_text: .assistant_text,
        error_code, error_project_id, project_scope})'
}

start_host
request 200 /v1/projects
assert_json '. == {"projects":[]}'
request 400 /v1/explorations/not-a-uuid
assert_json '. == {"code":"invalid_request"}'
request 404 "/v1/explorations/$wide"
assert_json '. == {"code":"exploration_not_found"}'
get_plan
expect_body 'all(.turns[]; has("exploration_id") and .exploration_id == null)'
expect_body --arg id "$legacy" --arg second "$legacy_running" '
    (.turns | length) == 2 and (.turns[0] | .request_id == $id and .status == "completed"
      and .assistant_text == "Legacy answer" and .project_scope == [])
    and (.turns[1] | .request_id == $second and .status == "interrupted"
      and .error_code == "host_interrupted" and .assistant_text == "private old partial" and .project_scope == [])'
scoped 200 "$legacy" 'Legacy greeting' '[]'
assert_json 'has("exploration_id") and .exploration_id == null and .status == "completed" and .project_scope == []'

register 400 relative/path
assert_json '. == {"code":"invalid_request"}'
fixture_git init -q --template='' "$repos/unborn"
fixture_git init -q --bare --template='' "$repos/bare"
mkdir "$repos/not-a-repository"
for invalid in "$repos/missing" "$repos/not-a-repository" "$repos/unborn" "$repos/bare"; do
    register 422 "$invalid"
    assert_json '. == {"code":"invalid_checkout"}'
done

register 201 "$api/src"
expect_body --arg root "$api" '.root_path == $root and .name == "api"'
first_record=$(jq -c . "$body")
api_id=$(jq -er .project_id "$body")
for alternate in "$api" "$repos/alias" "$repos/linked"; do
    register 200 "$alternate"
    expect_body --argjson original "$first_record" '. == $original'
done
register 201 "$desktop"
desktop_id=$(jq -er .project_id "$body")
register 201 "$third"
third_id=$(jq -er .project_id "$body")
[ "$api_id" != "$third_id" ] || fail 'Independent clones deduplicated by remote'
request 200 /v1/projects
expect_body '(.projects | length) == 3 and ([.projects[].project_id] | unique | length) == 3'
registry=$(jq -c '.projects | sort_by(.project_id)' "$body")

wide_text='Compare the registered pair.'
narrow_text='Which field is in the API now?'
api_scope=$(jq -nc --arg a "$api_id" '[$a]')
wide_scope=$(jq -nc --arg a "$api_id" --arg d "$desktop_id" '[$a,$d]')
scoped 400 "$wide" "$wide_text" '["bad-id"]'
assert_json '. == {"code":"invalid_request"}'
many=$(jq -nc '[range(1;10) | "00000000-0000-4000-8000-00000000000" + tostring]')
scoped 400 "$wide" "$wide_text" "$many"
assert_json '. == {"code":"invalid_request"}'
scoped 422 "$wide" "$wide_text" '["00000000-0000-4000-8000-000000000001"]'
assert_json '. == {"code":"unknown_project"}'
scoped 202 "$wide" "$wide_text" "$wide_scope"
expect_body --argjson ids "$wide_scope" '
    .status == "running" and .assistant_text == "" and ([.project_scope[].project_id] == ($ids|sort))
    and all(.project_scope[]; .commit == null)'
wide_link=$(jq -er .exploration_id "$body")
reordered=$(jq -nc --arg a "$api_id" --arg d "$desktop_id" '[($d|ascii_upcase),$a,$d]')
scoped 200 "$wide" "$wide_text" "$reordered"
expect_body --arg link "$wide_link" '.status == "running" and .exploration_id == $link'
scoped 409 "$wide" "$wide_text" "$api_scope"
assert_json '. == {"code":"request_id_conflict"}'
scoped 409 "$legacy" 'Legacy greeting' "$api_scope"
assert_json '. == {"code":"request_id_conflict"}'

tries=200
while [ ! -f "$data/selection-ready" ]; do
    [ "$tries" -gt 0 ] || fail 'Scoped answer did not reach rendezvous'
    tries=$((tries - 1))
    sleep .1
done
get_plan
scope_v1=$(jq -nc --arg a "$api_id" --arg ac "$api_v1" --arg d "$desktop_id" --arg dc "$desktop_commit" '
    [{project_id:$a,name:"api",commit:$ac},{project_id:$d,name:"desktop",commit:$dc}] | sort_by(.project_id)')
expect_body --arg id "$wide" --argjson scope "$scope_v1" '
    .turns[-1] | .request_id == $id and .project_scope == $scope and .assistant_text == "" and .status == "running"'

scoped 200 "$wide" "$wide_text" "$wide_scope"
check_detail
expect_body --arg link "$wide_link" --argjson scope "$scope_v1" '
    .exploration_id == $link and .status == "running" and .findings_text == "" and .project_scope == $scope'
request 200 "/v1/explorations/$(printf %s "$wide_link" | tr 'a-f' 'A-F')"
expect_body --arg link "$wide_link" '.exploration_id == $link'

# Deliberately move HEAD while the answer is paused. The answer must still use
# the originally recorded OIDs; the next, narrower turn must see the new commit.
printf '%s\n' 'API-COMMITTED-v2: route still returns status.' >"$api/src/route impl.rs"
fixture_git -C "$api" add -- 'src/route impl.rs'
fixture_git -C "$api" commit -qm 'New HEAD after path selection'
api_v2=$(fixture_git -C "$api" rev-parse HEAD)
printf '%s\n' 'DIRTY-WORKTREE' >"$api/src/route impl.rs"
prior_api_status=$(fixture_git -C "$api" status --porcelain)
: >"$data/continue-selection"
poll_turn '.turns[-1].status == "completed"'
wide_answer="WIDE-ANSWER api:src/route impl.rs@$api_v1; desktop:ui/render view.ts@$desktop_commit"
expect_body --arg answer "$wide_answer" --argjson scope "$scope_v1" '
    .turns[-1] | .assistant_text == $answer and .project_scope == $scope'
stop_host TERM
# For one crash probe, hold the terminal ACP frame after forwarding a real
# visible fixture chunk. The fixture and its assertions are otherwise unchanged.
ln -s "$SAKTI_VIBE_ACP_BIN" "$scratch/original-acp"
cat >"$scratch/gated-acp" <<'GATE'
#!/bin/sh
set -eu
original="$(dirname "$0")/original-acp"
[ -f "$SAKTI_HOST_DATA_DIR/hold-answer" ] || exec "$original"
"$original" | while IFS= read -r frame; do
    printf '%s\n' "$frame"
    case "$frame" in
        *NARROW-ANSWER*)
            remaining=150
            while [ -f "$SAKTI_HOST_DATA_DIR/hold-answer" ] && [ "$remaining" -gt 0 ]; do
                remaining=$((remaining - 1)); sleep .1
            done ;;
    esac
done
GATE
chmod +x "$scratch/gated-acp"
export SAKTI_VIBE_ACP_BIN="$scratch/gated-acp"
start_host
request 200 /v1/projects
expect_body --argjson projects "$registry" '(.projects | sort_by(.project_id)) == $projects'
scoped 200 "$wide" "$wide_text" "$wide_scope"
expect_body --arg answer "$wide_answer" --argjson scope "$scope_v1" '
    .status == "completed" and .assistant_text == $answer and .project_scope == $scope'
expect_body --arg link "$wide_link" '.exploration_id == $link'
check_detail
crash=16ecbd21-4b83-41a1-81ac-000000000008
: >"$data/hold-answer"
scoped 202 "$crash" "$narrow_text" "$api_scope"
crash_link=$(jq -er .exploration_id "$body")
poll_turn '.turns[-1] | .status == "running" and (.assistant_text | startswith("NARROW-ANSWER"))'
scoped 200 "$crash" "$narrow_text" "$api_scope"
check_detail
partial=$(jq -er .findings_text "$body")
stop_host KILL
rm "$data/hold-answer"
start_host
scoped 200 "$crash" "$narrow_text" "$api_scope"
expect_body --arg link "$crash_link" --arg text "$partial" --arg pin "$api_v2" '
    .exploration_id == $link and .status == "interrupted" and .error_code == "host_interrupted"
    and .assistant_text == $text and .project_scope[0].commit == $pin'
check_detail
scoped 202 "$narrow" "$narrow_text" "$api_scope"
poll_turn '.turns[-1].status == "completed"'
expect_body --arg answer "NARROW-ANSWER api:src/route impl.rs@$api_v2" --arg id "$api_id" \
    --arg commit "$api_v2" --arg previous "$wide_answer" '
    (.turns[-1] | .assistant_text == $answer and .project_scope == [{project_id:$id,name:"api",commit:$commit}])
    and any(.turns[]; .assistant_text == $previous)'

scoped 202 "$empty_evidence" 'Try a missing evidence path.' "$api_scope"
poll_turn '.turns[-1].status == "completed"'
assert_json '.turns[-1].assistant_text == "The requested path is absent from the pinned evidence."'
post 202 "$plain" 'Continue without Projects.'
poll_turn '.turns[-1].status == "completed"'
assert_json '.turns[-1] | .assistant_text == "Plain answer." and .project_scope == []'
scoped 200 "$plain" 'Continue without Projects.' '[]'
assert_json '.status == "completed"'

[ "$(fixture_git -C "$api" status --porcelain)" = "$prior_api_status" ] || fail 'Working tree changed'
[ "$(cat "$api/src/route impl.rs")" = DIRTY-WORKTREE ] || fail 'Dirty file was overwritten'
[ "$(fixture_git -C "$api" rev-parse HEAD)" = "$api_v2" ] || fail 'API HEAD changed'
[ "$(fixture_git -C "$desktop" rev-parse HEAD)" = "$desktop_commit" ] || fail 'Desktop HEAD changed'
[ "$(fixture_git -C "$third" rev-parse HEAD)" = "$third_commit" ] || fail 'Unselected HEAD changed'
mv "$desktop" "$repos/away"
scoped 202 "$unavailable" 'Must fail unavailable.' "$wide_scope"
poll_turn '.turns[-1].status == "failed"'
expect_body --arg id "$desktop_id" '.turns[-1] | .error_code == "project_unavailable"
    and .error_project_id == $id and .assistant_text == ""
    and any(.project_scope[]; .project_id == $id and .commit == null)'
scoped 200 "$unavailable" 'Must fail unavailable.' "$wide_scope"
check_detail

stop_host TERM
# Build a real v1 database directly from its frozen legacy DDL, not by
# downgrading a v2 DB. Saved names differ from today's registry on purpose.
data="$scratch/v1-data"
export SAKTI_HOST_DATA_DIR="$data"
mkdir "$data"
v1_schema="$repo/apps/host/sql/migrations/001b-plan.sql"
python3 - "$data/host.sqlite3" "$v1_schema" "$wide" "$unavailable" "$plain" "$narrow" "$api_id" "$desktop_id" "$api_v1" <<'PY'
import pathlib, sqlite3, sys
path, schema, done, failed, plain, running, api, desktop, pin = sys.argv[1:]
with sqlite3.connect(path) as db:
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(pathlib.Path(schema).read_text())
    db.executescript("""
        CREATE UNIQUE INDEX only_one_running ON plan_turns(status) WHERE status='running';
        PRAGMA user_version=1;
    """)
    for project, name in [(api, "renamed api"), (desktop, "renamed desktop")]:
        db.execute("INSERT INTO projects VALUES(?,?,?,?)", (project, name, "/unused/"+name, "/unused/"+name+"/.git"))
    db.executemany("INSERT INTO plan_turns VALUES(?,?,?,?,?,?,?)", [
        (2, done, "completed", "  v1 done  ", "  exact findings\n", None, None),
        (8, failed, "failed", "v1 failure", "failure partial", "project_unavailable", desktop),
        (10, plain, "completed", "legacy unscoped", "plain answer", None, None),
        (15, running, "running", "v1 pending", "résumé\npartial", None, None)])
    db.executemany("INSERT INTO plan_turn_projects VALUES(?,?,?,?)", [
        (done, api, "saved api", pin), (failed, api, "saved api", pin),
        (failed, desktop, "saved desktop", None), (running, api, "saved api", pin)])
PY
start_host
get_plan
expect_body --arg done "$wide" --arg failed "$unavailable" --arg plain "$plain" --arg running "$narrow" '
    [.turns[].request_id] == [$done,$failed,$plain,$running] and
    (.turns[2] | has("exploration_id") and .exploration_id == null and .project_scope == [])'
scoped 200 "$wide" '  v1 done  ' "$api_scope"
check_detail
expect_body --arg id "$api_id" --arg pin "$api_v1" '.status == "completed" and .findings_text == "  exact findings\n"
    and .project_scope == [{project_id:$id,name:"saved api",commit:$pin}]'
scoped 200 "$unavailable" 'v1 failure' "$wide_scope"
check_detail
expect_body --arg id "$desktop_id" '.status == "failed" and .error_code == "project_unavailable"
    and .error_project_id == $id and .findings_text == "failure partial"
    and any(.project_scope[]; .project_id == $id and .name == "saved desktop" and .commit == null)'
scoped 200 "$narrow" 'v1 pending' "$api_scope"
check_detail
expect_body --arg pin "$api_v1" '.status == "interrupted" and .error_code == "host_interrupted" and .error_project_id == null
    and .findings_text == "résumé\npartial" and .project_scope[0].commit == $pin'
get_plan
before_restart=$(jq -c . "$body")
stop_host TERM
start_host
get_plan
expect_body --argjson original "$before_restart" '. == $original'
python3 - "$data/host.sqlite3" <<'PY'
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    # This smoke also runs in the joined service batch, after migrations 2→3→4.
    assert db.execute("PRAGMA user_version").fetchone()[0] >= 2
    assert db.execute("PRAGMA foreign_key_check").fetchall() == []
    assert db.execute("SELECT count(*) FROM explorations").fetchone() == (3,)
    assert db.execute("SELECT count(*) FROM exploration_projects").fetchone() == (4,)
    assert db.execute("SELECT count(*) FROM sqlite_schema WHERE name='plan_turn_projects'").fetchone() == (0,)
    # This disposable DB has no work pending. Force the real store read to fail.
    db.execute("ALTER TABLE explorations RENAME TO smoke_unavailable")
PY
link=$(jq -r '.turns[0].exploration_id' "$body")
request 503 "/v1/explorations/$link"
assert_json '. == {"code":"store_unavailable"}'
stop_host TERM
printf '%s\n' 'Plan smoke passed, including scoped Exploration, replay and v0/v1 migration'
