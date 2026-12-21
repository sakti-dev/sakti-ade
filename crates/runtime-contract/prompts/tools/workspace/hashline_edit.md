Apply line-anchored edits using [path#TAG] from read.

Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Single file per call: [path#TAG] header + PUT N.=M: / PUT <N: / PUT >N: / CUT N.=M + '+' payload rows. For whitespace-sensitive fallback edits, reread the affected lines with format: "raw"; keep anchor headers and line numbers out of patch context and replacement text.

{input:'[README.md#1A2B]\nPUT 1.=1:\n+# Ready'}