# Shared mission fixtures

Frozen examples consumed by protocol tests and the parallel workers. Runtime endpoints are not implemented yet.
See docs/plans/parallel-plan-services.md for exact methods, statuses, validation, ownership and integration. All nullable keys must be present on output. Serde is structural, not semantic validation.

## Error response status mapping

- `error-invalid_request.json`: HTTP 400.
- `error-request_id_conflict.json`: HTTP 409.
- `error-stale_revision.json`: HTTP 409.
- `error-request_too_large.json`: HTTP 413.
- `error-unknown_agent.json`: HTTP 422.
- `error-agent_unavailable.json`: HTTP 422.
- `error-unsupported_configuration.json`: HTTP 422.
- `error-profile_mismatch.json`: HTTP 422.
- `error-store_unavailable.json`: HTTP 503.
- `error-profile_limit_reached.json`: HTTP 409.
- `error-revision_exhausted.json`: HTTP 409.
- `error-proposal_not_found.json`: HTTP 404.
- `error-mission_not_found.json`: HTTP 404.
- `error-origin_turn_not_found.json`: HTTP 404.
- `error-leader_attempt_conflict.json`: HTTP 409.
- `error-unknown_project.json`: HTTP 422.
- `error-project_unavailable.json`: HTTP 422.
- `error-base_unavailable.json`: HTTP 422.
- `error-exploration_unavailable.json`: HTTP 422.
- `error-origin_turn_not_completed.json`: HTTP 422.
- `error-selection_required.json`: HTTP 422.

The error vocabulary is shared; individual routes only emit the applicable codes documented in the contract.
