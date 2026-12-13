#!/usr/bin/env bash
set -euo pipefail
[[ ${SAKTI_NATIVE_LIVE:-} == 1 ]] || { echo 'Live opt-in required' >&2; exit 2; }
# Do not guess the target directory, reuse stale glob matches or run a
# production binary with a hidden environment switch.
SAKTI_NATIVE_TEST_HOST=$(
  cargo test --locked -p sakti-host --bin sakti-host --no-run --message-format=json |
  python3 -I -c '
import json, sys
artifacts = [json.loads(line) for line in sys.stdin]
[exe] = [m["executable"] for m in artifacts if m["reason"] == "compiler-artifact"
         and m["target"]["name"] == "sakti-host" and m["target"]["kind"] == ["bin"]
         and m["profile"]["test"] and m.get("executable")]
print(exe)'
)
export SAKTI_NATIVE_TEST_HOST
exec cargo test --locked -p sakti-host --test native_resume_conformance -- \
  --ignored --exact real_host_restart_matrix --nocapture --test-threads=1
