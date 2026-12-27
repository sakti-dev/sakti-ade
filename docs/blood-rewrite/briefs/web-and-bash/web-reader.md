# Native web transport and reader

| Artifact | Work |
| --- | --- |
| `apps/host-blood/iroh/src/bin/sakti-web-fetch.rs` | Keep `read_request` as the bounded single-frame input seam. Replace the placeholder reply with a native transport and renderer using the existing reader crate. |
| `apps/host-blood/iroh/Cargo.toml` | Own helper dependencies and preserve the package's default Iroh binary. Parent owns the root lockfile and Forge build. |
| `apps/host/src/toolkits/workspace/web_fetch.rs` | Match validation, socket pinning on every hop, redirects, deadlines, retries, decompression bounds, Reader steps and page/failure mapping. Reuse the current behavior as the reference. |
| `crates/web-reader` | Use the existing renderer and site handling API. The helper does not know about Host admission, SQLite, or artifact ownership. |

Request on stdin is one JSON object with `url`, `format` and
`timeout_ms`. The timeout is the remaining budget, possibly below the
user-visible minimum. Strictly validate it and never extend it. Success
on stdout is one JSON object with `ok: true` and `page` containing
`final_url`, `status`, `content_type`, `format`, `content`,
`truncated`, and optional `title`. Failure has `ok: false`, `code`
and `message`. Keep exit, pipe and JSON errors observable by the parent.
Do not add a production override for private addresses or a browser.
Use controlled tests for expected blocking, bounded fetch and rendering.
The hand-written frame is the starter. The crate-aware request path uses
async network and third-party service types without a useful typed port.
