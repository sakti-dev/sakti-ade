# Project to Plan interfaces

These are the shared seams for the first Project → Plan → agent flow. The
[port map](MAP.md) tracks the wider rewrite. The [Rust Plan contract](../architecture/protocol.md#global-plan)
is the reference for validation, idempotency, and public responses.

| Interface | Owner and consumers |
| --- | --- |
| [Plan Store](../../apps/host-blood/src/plan/store.blood) | SQLite implements it. Plan drives it. A temporary in-memory adapter can exercise the same contract while SQLite work proceeds. |
| [Plan Journal](../../apps/host-blood/src/conversations/journal.blood) | SQLite implements this read seam over the same commit stream. The Blood Iroh subscriber consumes it. |
| [Agent Adapter](../../apps/host-blood/src/agents/adapter.blood) | A provider adapter and a deterministic fake implement it. Plan starts and owns the lifecycle of each accepted run. |
| [Project registry](../../apps/host-blood/src/projects/types.blood) | Plan resolves Project IDs from the registry and copies public identity into the turn. The UI can list and select Projects through the existing registry request. |

## Plan acceptance and storage

- Plan validates UUIDv4 request IDs and Project UUIDs, rejects blank text, limits text to 8 KiB UTF-8, and normalizes Project IDs by deduplicating and sorting them. It preserves the original user text.
- Use `Store.find` to replay an existing request before checking current Project or provider availability. Compare exact text, canonical Project IDs, and the requested selection. Equal submissions return the saved turn. Differences return a request ID conflict.
- `Store.accept` repeats the duplicate check atomically before checking for a running turn. It saves the requested selection separately from the effective selection, saves the ordered public Project scope, and commits the start event together with the turn. Only `Acceptance.Created` launches an agent.
- `append_text` commits assistant text and its journal event together. `finish` commits the terminal state and its event together. Both reject stale or completed turns. After an uncertain storage failure, read the committed state before deciding what to do. The interface has no idempotency key for individual chunks.
- `recover` ends an unfinished turn as interrupted and keeps any committed partial text. Plan calls it before serving requests. The Host holds the data directory's process lock for startup, runtime, and shutdown.

## Journal and agent lifecycle

- The first journal covers `plan/captain`. Sequence numbers start at 1 and increase across turns. `read_after(0)` starts at the first available event. `Current` means the cursor is at the head. `Resync` tells the caller to reload when a cursor is ahead of the head or history after it is unavailable.
- `Store.snapshot` returns turns and the journal head from the same committed view. The transport projects journal entries into the existing `seq`, `scope`, `id`, `turn_id`, `ts_ms`, and `event` fields. Terminal events use the original status and error strings. Iroh advances a subscription cursor only after producing the corresponding frame.
- For a new request, Plan gives the Agent Adapter the explicit selection or configured default. `Adapter.resolve` validates it and returns the effective configuration without starting a run. The run receives that frozen selection, the prompt, and allowed completed history. The adapter owns provider process I/O and returns pending, a text delta, completion, or a typed failure. A run handle stays local to the adapter and is cleaned up on completion, error, cancellation, or shutdown.
- For the first end-to-end run, use a fresh provider session and a configured default selection. Scoped repository evidence, provider session resumption, and full agent preferences remain follow-on work. Preserve the requested Project IDs and selection so later adapters can use the same submission contract.

## Iroh integration

Use the current JSON request envelope for `GET /v1/plan` and `POST /v1/plan/turns`.
The response remains `{"status": …, "body": …}`. Project selection uses the
existing Project registry request. The first Plan implementation will add
these routes and connect the existing `--subscribe` envelope to the durable
journal. See the [Host README](../../apps/host-blood/README.md) for the current
standalone and fixture commands.
