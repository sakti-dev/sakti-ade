#!/usr/bin/env bash
set -euo pipefail

app=$(cd -- "$(dirname -- "$0")/.." && pwd)
repo=$(cd -- "$app/../.." && pwd)
pin=430022e57b26604c9ea329e3c05abd0f8b3e83ba
staging=$(mktemp -d)
trap 'rm -rf -- "$staging"' EXIT
git init -q "$staging/upstream"
git -C "$staging/upstream" fetch -q --depth=1 https://github.com/anomalyco/psychoscript.git refs/tags/v0.21.0
test "$(git -C "$staging/upstream" rev-parse FETCH_HEAD)" = "$pin"
git -C "$staging/upstream" checkout -q --detach FETCH_HEAD

cd "$staging/upstream/blood"
bash psychoscript/deps.sh
mkdir -p "$app/target" "$repo/target"
bash "$app/psychoscript-helper/stage.sh" "$staging/upstream/blood" "$app/target/sakti-psychoscript-helper"
cp -f "$app/target/sakti-psychoscript-helper" "$repo/target/sakti-psychoscript-helper"
