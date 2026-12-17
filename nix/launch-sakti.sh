host_address=127.0.0.1:47735
health_url="http://$host_address/v1/health"
IFS= read -r launch_id </proc/sys/kernel/random/uuid
host_pid=
client_pid=

# ShellCheck does not see the EXIT trap as a call.
# shellcheck disable=SC2329
cleanup() {
    for pid in "$client_pid" "$host_pid"; do
        [ -n "$pid" ] || continue
        kill -TERM "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
    done
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if curl --noproxy 127.0.0.1 --max-time 1 -fsS -o /dev/null "$health_url" 2>/dev/null; then
    printf 'A Sakti Host is already running on %s. Stop it before launching Sakti.\n' "$host_address" >&2
    exit 1
fi

SAKTI_HOST_ADDR="$host_address" SAKTI_HOST_LAUNCH_ID="$launch_id" "$host" &
host_pid=$!
for (( attempt=0; attempt<30; attempt++ )); do
    if marker=$(curl --noproxy 127.0.0.1 --max-time 1 -fsS -o /dev/null \
        -w '%header{x-sakti-host-launch}' "$health_url" 2>/dev/null) &&
        [ "$marker" = "$launch_id" ]; then
        "$client" "$@" &
        client_pid=$!
        status=0
        wait "$client_pid" || status=$?
        client_pid=
        exit "$status"
    fi
    if ! kill -0 "$host_pid" 2>/dev/null; then
        printf 'Sakti Host exited before it was ready. See ~/.sakti/logs/host.ndjson.\n' >&2
        exit 1
    fi
    sleep 1
done
printf 'Timed out waiting for Sakti Host at %s. See ~/.sakti/logs/host.ndjson.\n' "$host_address" >&2
exit 1
