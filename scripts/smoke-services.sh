#!/usr/bin/env bash
set -euo pipefail
repo=$(git rev-parse --show-toplevel)
cd "$repo"
if [[ ${SAKTI_SMOKE_HOST_BIN+x} == x ]]; then
  host=$SAKTI_SMOKE_HOST_BIN
else
  cargo build --locked -p sakti-host -p sakti-codemode-helper
  target=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.target_directory')
  host="$target/debug/sakti-host"
fi
[[ $host == /* && -x $host && -x ${host%/*}/sakti-codemode-helper ]]
scratch=$(mktemp -d)
pid=
cleanup() {
  local status=$?
  if [[ -n "$pid" ]]; then kill -TERM "$pid" 2>/dev/null || true; wait "$pid" || true; fi
  if (( status != 0 )) && [[ -s "$scratch/host.ndjson" ]]; then
    tail -c 65536 "$scratch/host.ndjson" >&2
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT
export SAKTI_HOST_DATA_DIR="$scratch/data" SAKTI_HOST_ADDR=127.0.0.1:0
export SAKTI_VIBE_ACP_BIN="$repo/apps/host/tests/fixtures/services-vibe-acp.py"
start() {
 "$host" >"$scratch/stdout" 2>"$scratch/host.ndjson" &
 pid=$!
 for ((i=0;i<100;i++)); do
   if address=$(jq -er 'select(.fields.event=="host_started")|.fields.address' "$scratch/host.ndjson"); then
     origin="http://$address"; return
   fi
   kill -0 "$pid" || { cat "$scratch/host.ndjson"; return 1; }
   sleep .1
 done
 cat "$scratch/host.ndjson"; return 1
}
request() {
 local expected=$1 path=$2; shift 2
 local actual
 actual=$(curl --noproxy '*' --max-time 5 -sS -o "$scratch/body" -w '%{http_code}' "$origin$path" "$@")
 [[ "$actual" == "$expected" ]] || { cat "$scratch/body"; printf 'Expected %s got %s for %s\n' "$expected" "$actual" "$path" >&2; return 1; }
}
post() { local status=$1 path=$2 body=$3; request "$status" "$path" -H 'Content-Type: application/json' --data-binary "$body"; }
wait_body() {
 local path=$1 filter=$2
 for ((j=0;j<200;j++)); do
   request 200 "$path"
   if jq -e "$filter" "$scratch/body" >/dev/null; then return; fi
   sleep .1
 done
 cat "$scratch/body"; cat "$scratch/host.ndjson"; return 1
}
start
request 200 /v1/agent-profiles; jq -e '.profiles==[]' "$scratch/body" >/dev/null
request 200 /v1/agents
jq -e 'any(.agents[]; .agent_id=="mistral-vibe" and .availability=="available")' "$scratch/body" >/dev/null || {
  printf '%s\n' 'Expected configured mistral-vibe to be available. Actual catalog:' >&2
  cat "$scratch/body" >&2
  exit 1
}
selection='{"configuration":{"agent_id":"mistral-vibe","model":null,"options":{}},"profile_id":null}'
choice="{\"request_id\":\"10000000-0000-4000-8000-000000000001\",\"selection\":$selection}"
post 200 /v1/agent-preferences/selections "$choice"
post 200 /v1/agent-preferences/selections "$choice"
jq -e 'any(.agents[]; .agent_id=="mistral-vibe" and .explicit_selections==1)' "$scratch/body" >/dev/null
for name in api desktop; do
 git init -q --initial-branch=main "$scratch/$name"
 git -C "$scratch/$name" -c user.name=Fixture -c user.email=fixture@example.invalid commit -q --allow-empty -m fixture
 post 201 /v1/projects "{\"path\":\"$scratch/$name\"}"
done
post 202 /v1/plan/turns '{"request_id":"20000000-0000-4000-8000-000000000001","text":"Implement the shared API and desktop feature with a shared acceptance check."}'
wait_body /v1/plan '.turns[0].status=="completed"'
wait_body '/v1/mission-proposals?origin_request_id=20000000-0000-4000-8000-000000000001' '.proposals|length==1'
proposal=$(jq -r '.proposals[0].proposal_id' "$scratch/body")
jq -e '.proposals[0].projects|length==2' "$scratch/body" >/dev/null
approval="{\"revision\":1,\"leader_selection\":$selection}"
post 201 "/v1/mission-proposals/$proposal/approval" "$approval"
mission=$(jq -r '.mission.mission_id' "$scratch/body")
post 200 "/v1/mission-proposals/$proposal/approval" "$approval"
jq -e --arg id "$mission" '.mission.mission_id==$id' "$scratch/body" >/dev/null
wait_body "/v1/missions/$mission" '.leader_attempt.status=="completed"'
jq -e '.phase=="specify" and (.projects|length==2) and (.leader_attempt.assistant_text|contains("Specify started"))' "$scratch/body" >/dev/null
kill -TERM "$pid"; wait "$pid"; pid=
start
request 200 "/v1/missions/$mission"
jq -e '.leader_attempt.status=="completed"' "$scratch/body" >/dev/null
request 200 /v1/agent-preferences
jq -e 'any(.agents[]; .explicit_selections==1)' "$scratch/body" >/dev/null
request 400 /v1/explorations/not-a-uuid
request 404 /v1/explorations/30000000-0000-4000-8000-000000000001
printf '%s\n' 'Services smoke passed: preparation, two-Project approval, ACP Leader, replay, preferences and restart'
