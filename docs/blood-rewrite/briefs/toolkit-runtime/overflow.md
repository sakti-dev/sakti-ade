# Code Mode overflow artifact publication

- Rust reference `apps/host/src/toolkits/codemode/store/mod.rs`,
  especially `stage_overflow`.
- Own `apps/host-blood/src/toolkits/codemode/artifact_publish.blood`
  and adjacent tests. Reuse the reader's file convention and
  `codemode_overflow_artifacts` schema. Parent owns process wiring.

Stage bounded overflow output for one Host-issued scope and publish
its receipt and file so interrupted publication fails cleanly.
Preserve private directories, checked ownership, bounded UTF-8
excerpts and replay behavior. First test publishes a disposable
artifact, reopens the store and reads the same bytes through the
existing reader. Cover rollback and refused overwrite on collision.
No suitable typed candidate was found in descriptor/file/SQL glue.
