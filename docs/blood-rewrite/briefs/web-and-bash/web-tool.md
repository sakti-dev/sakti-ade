# Blood web tool and result projection

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/web_fetch.blood` | Keep the strict argument and page records, `WebReader` service, and translated `web_fetch_max_chars` and `web_fetch_timeout_ms` bounds. Finish argument normalization, deadline selection, helper transport, UTF-8-safe character clipping and result wire fields. |
| `.scratch/blood-rewrite/web-and-bash/blood-limits/{translation.json,port.blood}` | Local typed translation of the two Rust clamps. `ba.py translate --rustc --verify` emitted two bodies with no TODOs. The generated bridge matched Rust on 64 seeded samples. |
| `docs/blood-rewrite/briefs/web-and-bash/web-reader.md` | Match the helper frame exactly. Decode one bounded response. Do not invoke a shell or let arguments choose a helper. |
| `apps/host/src/toolkits/workspace/web_fetch.rs` | Compare defaults, clamping, error shape, returned URL/status/format/title and truncation with Rust. |
| `apps/host-blood/src/toolkits/codemode/artifact_publish.blood` | Parent will bind overflow publication under the current Host-issued script owner. Return the full overflow content separately from its clipped reply or use an injected publication seam. |

Use configured `SAKTI_BLOOD_WEB_FETCH_HELPER` supplied by the Host.
Disallow malformed frames and cap stdout at 32 MiB to bound decoded JSON
including escaping. Kill and reap the helper when cancelled or timed out.
Check cancellation before publishing. Existing Code Mode process
helpers in `apps/host-blood/src/toolkits/codemode/process.blood` show the
Host-issued budget and guard pattern. Parent does catalog, dispatch and
role-gate integration. Test normal, clipped, Unicode, invalid, and failed
results with a fake WebReader or fake executable.
