# Restricted Worker and recovery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/recovery_contract.blood` | Use next_worker_generation or its exact checked semantics when advancing the persisted run. Respect the SQLite signed integer bound. |
| `.scratch/blood-rewrite/host-release-candidate/typed/port.blood` | Checked-increment starter generated from the Rust recovery step. |
| `apps/host-blood/src/transport/{build_runtime,multi_runtime,restricted_runtime,lifecycle_runtime}.blood` | Existing Worker paths and public controls. Prefer the common graph path when it accepts one Project. |
| `apps/host-blood/src/missions/work_slices/contract.blood` | Keep Claim, attempt ID and generation compatible. |
| `apps/host-blood/tests/plan_to_delivery.py` | Restricted provider fixture and lifecycle regression reference. Parent owns E2E. |

Own `src/workers`, `src/missions/work_slices` and Worker runtime files
listed above. Coordinate any lifecycle state or schema changes with the
parent. Bring Restricted Worker, one-shot consent and Resume All to one
Project (both ordinary graph admission and the legacy Build form when safe).
Prefer shared gates and current confined provider. Use fake ACP and the
existing confinement infrastructure. Preserve attempt/worktree when
resuming, increment generation, require fresh consent and reject stale
outcomes. Reconcile an already-recorded effect once or block ambiguities.
If a legacy Build cannot safely resume, document its exact durable state
and refusal code. No fallback to Full Access. First focused checks:
one-Project admission, then the same attempt with an older consent and a
fresh generation. Send the cutover lane the inherited Build states you
can adopt. Wire toolkits hooks with the parent.
