#!/usr/bin/env bash
set -euo pipefail

# Stage the Psychoscript helper in an isolated Blood workspace. The caller
# supplies an already prepared Psychoscript workspace with pkg/{regex,verify}
# present, so this step never touches the network.
if [ "$#" -ne 2 ]; then
    echo "usage: $0 WORKSPACE_SOURCE OUTPUT_HELPER" >&2
    exit 2
fi

app=$(cd -- "$(dirname -- "$0")/.." && pwd)
workspace_source=$1
output=$2
case "$output" in
    /*) ;;
    *) output="$PWD/$output" ;;
esac
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT

cp -R -- "$workspace_source/." "$stage/workspace"
chmod -R u+w "$stage/workspace"
cd "$stage/workspace"
patch --batch --forward -p1 < "$app/psychoscript-helper/host-call-location.patch"

mkdir -p helper/src/__test__
cp "$app/src/contracts/codemode.blood" helper/src/contracts_codemode.blood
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
blood build host_blood.toolkits.codemode.main -o "$stage/sakti-psychoscript-helper"
mkdir -p "$(dirname -- "$output")"
mv -- "$stage/sakti-psychoscript-helper" "$output"
