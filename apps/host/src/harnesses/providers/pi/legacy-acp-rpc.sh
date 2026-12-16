#!/bin/sh
# pi-acp 0.0.36 supplies only these argv shapes. Any persisted path comes from the Host.
set -eu
case "$#" in
  3) ;;
  5) [ "$4" = "--session" ] || exit 64 ;;
  *) exit 64 ;;
esac
[ "$1" = "--mode" ] && [ "$2" = "rpc" ] && [ "$3" = "--no-themes" ] || exit 64
umask 077
if [ -n "${SAKTI_PI_PLAN_SESSION:-}" ]; then
  set -- --session "$SAKTI_PI_PLAN_SESSION"
else
  set -- --no-session
fi
run_pi() {
  if [ -n "${SAKTI_PI_RPC_BIN:-}" ]; then
    exec "$SAKTI_PI_RPC_BIN" --mode rpc "$@"
  fi
  exec "$SAKTI_PI_NODE" "$SAKTI_PI_ENTRY" --mode rpc "$@"
}
# No discovered extensions. Only the pinned, Host-authored MCP client.
if [ -n "${SAKTI_PI_LIFECYCLE_EXTENSION:-}" ]; then
  printf '%s' "pi-0.99.0:scoped-lifecycle" > "$SAKTI_PI_RECEIPT"
  if [ -n "${SAKTI_PI_REVIEW_SCHEMA:-}" ]; then
    set -- "$@" --no-builtin-tools
  fi
  run_pi "$@" --no-extensions --extension "$SAKTI_PI_LIFECYCLE_EXTENSION" --no-skills --no-prompt-templates --no-themes --no-context-files --no-approve --offline
fi
printf '%s' "pi-0.99.0:no-tools:no-extensions" > "$SAKTI_PI_RECEIPT"
run_pi "$@" --no-tools --no-extensions --no-skills --no-prompt-templates --no-themes --no-context-files --no-approve --offline
