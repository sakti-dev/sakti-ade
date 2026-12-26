# Plan cancellation and terminal fencing

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/plan/exploration_contract.blood` | PlanCancelRequest, PlanCancelAck, and PlanCancelError. |
| `apps/host-blood/src/plan/cancellation.blood` | Provided `PLAN_CANCEL_SQLITE_SCHEMA` is the additive receipt table. Parent installs it via Reylo. |
| `apps/host-blood/src/plan/{sqlite,turns}.blood` | Plan terminal guards and shared `plan_append_journal` transaction helper. |
| `apps/host/src/plan/{mod,recovery}.rs` and `apps/host-blood/src/missions/specify/controls.blood` | Interruption boundaries, explicit cancel and durable replay patterns. |

Own `plan/cancellation.blood` and
`plan/__test__/cancellation_tests.blood`. Expose
`cancel_plan_turn(path, turn_request_id, request, ts_ms) -> bool`
with Fs/Clock and PlanCancelError. True means accepted, false exact
replay. Explicit cancel gets a request UUID and target turn UUID. Accept
the running turn only and persist the receipt, terminal Plan row,
matching Exploration row when present, and one journal event in one
immediate transaction. Match replay before the state precondition.
A receipt reused for a different target conflicts. Keep the existing
Plan wire interruption vocabulary `host_interrupted` in the terminal
rows and event because Reylo constrains those columns. The receipt and
public acknowledgement distinguish explicit cancel from restart.
Existing append/finish predicates fence late results. The parent owns
the wire route `POST /v1/plan/turns/{turn_request_id}/cancel` and live
ACP polling of the durable Plan state. No new transport fields needed.

Typed translation has no standalone target for the cancellation write.
Use the receipt schema and existing Plan journal helper. First test
cancel after a partial delta, exact replay, later append refusal and
the matching Exploration state. Cover not found and stale turn.

Handoff: report focused checks and results, which generated behavior you
kept, what took the most iteration, and what example would have helped.
If there was no translated body, report the first runnable check that
unblocked the lane.
