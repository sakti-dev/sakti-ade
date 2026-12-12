#!/bin/sh
# pi-acp 0.0.36 requests only these two fresh-session argv shapes.
# Ignore the supplied session *path*: conversation history belongs to the Host.
set -eu
case "$#" in
  3) ;;
  5) [ "$4" = "--session" ] || exit 64 ;;
  *) exit 64 ;;
esac
[ "$1" = "--mode" ] && [ "$2" = "rpc" ] && [ "$3" = "--no-themes" ] || exit 64
umask 077
printf '%s' "pi-0.99.0:no-tools:no-extensions" > "$SAKTI_PI_RECEIPT"
exec "$SAKTI_PI_NODE" "$SAKTI_PI_ENTRY" --mode rpc --no-session --no-tools --no-extensions --no-skills --no-prompt-templates --no-themes --no-context-files --no-approve --offline
