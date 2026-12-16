# Shared chat contract fixtures

Each scenario supplies its first `snapshot`, chronological `feed` responses in delivery order, and scenario assertions under `expect`. Treat cursor strings as opaque. `read-errors.json` covers read failures separately. All data is synthetic.

| Fixture | Main assertions |
| --- | --- |
| `captain-proposal.json` | Ordinary turn has no proposal row. A real staged proposal can appear before the originating turn completes. Approval settles the same card. The mutation test double should simulate a lost first approval response and require the original write identity on retry. |
| `specify-revision-conflict.json` | A stale action becomes inert. The current revision is shown without approving it or discarding a user draft. |
| `worker-activity.json` | Two calls have the same relative file path in distinct Projects. The second finishes first. The final delivery repeats the older page. Keep both file identities, original call order, settled permission, and final text. |
| `worker-previous-attempt.json` | Read-only history retains the prior attempt’s partial reply. |
| `partial-merge.json` | Partial merge offers repair and stays in review. Only the confirmed merge settles the same transition card. |
| `interrupted-observation.json` | Retain partial text after terminal failure and show one error. A missing proposal produces no row. |
| `long-history.json` | Load the final 80 turns of a 4,000-turn history and update the live reply while the viewport is scrolled up. For older-page tests, generate turns 1 through 3920 using the completed rows in the fixture as a template, keeping `long-N`, `history-N` and `order: N`. Return pages in ascending order. |
| `read-errors.json` | Preserve the last verified snapshot on transient errors. An expired cursor requests one new snapshot. |

These fixtures fix the snapshot/change seam. The Client and Host tests for later phases should consume the same cases. Tests of the old role-specific routes can continue using the fixtures in the sibling directories.
