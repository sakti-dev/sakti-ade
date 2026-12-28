# Verify skill read and list

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/skills/verify_reader.blood` | Reuse `verify_skill_request` and `verify_skill_list_page`. The request parser passed both focused tests for null defaults, clamping and malformed inputs. Add inventory lookup and reply behavior. |
| `apps/host/src/toolkits/skill_reader.rs` | Port `codemode_skill`, `codemode_skill_list`, and their enabled inventory semantics. |
| `apps/host-blood/src/skills/read_tool_request.blood` | Reuse paging, offsets, path validation, and size limits where they match. |
| `apps/host-blood/src/skills/install.blood` and `src/skills/role_glue.blood` in the Blood package | Reuse checked filesystem reads and catalog helpers while preserving the Verify contract. |

Own the reader implementation and its focused tests. Verify reads the
live enabled managed and local catalog in Rust. Match name deduplication,
disabled entries, legacy managed skill visibility, supporting files,
pagination, and the exact reply shapes. Reuse existing descriptor-checked
file access. Keep Worker pinned review revisions and other role grants
unchanged. Parent supplies the Verify grant and live review fence and
runs the public Iroh acceptance. This lane is storage and filesystem
composition. Follow the shared worker guide.

The provider disconnected during resume. The integration owner verified
the parser with `blood check --all-errors` and
`blood test src/skills/__test__/verify_reader_tests.blood` in the disposable
Host package. Keep the grant closed until the managed and local inventory
and file reads are wired.
