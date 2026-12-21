Apply a multi-file Codex-format patch (*** Begin Patch ... *** End Patch).

Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Supports Add File, Delete File, Update File, and Move to. For whitespace-sensitive fallback edits, reread the affected lines with format: "raw"; keep anchor headers and line numbers out of patch context and replacement text.

{input:'*** Begin Patch\n*** Update File: README.md\n@@\n-Draft\n+Ready\n*** End Patch'}