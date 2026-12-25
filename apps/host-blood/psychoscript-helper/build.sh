#!/usr/bin/env bash
set -euo pipefail

app=$(cd -- "$(dirname -- "$0")/.." && pwd)
pin=430022e57b26604c9ea329e3c05abd0f8b3e83ba
staging=$(mktemp -d)
trap 'rm -rf -- "$staging"' EXIT
git init -q "$staging/upstream"
git -C "$staging/upstream" fetch -q --depth=1 https://github.com/anomalyco/psychoscript.git refs/tags/v0.21.0
test "$(git -C "$staging/upstream" rev-parse FETCH_HEAD)" = "$pin"
git -C "$staging/upstream" checkout -q --detach FETCH_HEAD

cd "$staging/upstream/blood"
bash psychoscript/deps.sh
mkdir -p helper/src/__test__ "$app/target"
for source in contract frame helper catalog; do
    cp "$app/src/toolkits/codemode/$source.blood" helper/src/
done
for source in "$app"/psychoscript-helper/*.blood.in; do
    cp "$source" "helper/src/$(basename "${source%.in}")"
done
for source in "$app"/psychoscript-helper/__test__/*.blood.in; do
    cp "$source" "helper/src/__test__/$(basename "${source%.in}")"
done
cp "$app/src/toolkits/codemode/__test__/frame_tests.blood" helper/src/__test__/
cat > workspace.blood <<'WORKSPACE'
Workspace {
    members: ["helper", "psychoscript", "pkg/*"]
}
WORKSPACE
cat > helper/package.blood <<'PACKAGE'
Package {
    name: "host_blood"
    entry: "host_blood.toolkits.codemode.main"
    deps: [Dep { name: "psychoscript", caps: [] }]
    caps: [.Clock, .Stdio]
}
PACKAGE
blood load --stage-only .
blood test helper/src/__test__/psychoscript_tests.blood
blood build host_blood.toolkits.codemode.main -o "$staging/sakti-psychoscript-helper"
mv -- "$staging/sakti-psychoscript-helper" "$app/target/sakti-psychoscript-helper"
