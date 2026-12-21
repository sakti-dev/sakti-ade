Apply disjoint exact replacements atomically.

Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Each old_text must occur exactly once in the original. For whitespace-sensitive fallback edits, reread the affected lines with format: "raw"; keep anchor headers and line numbers out of patch context and replacement text.

{path:'README.md',edits:[{old_text:'Draft',new_text:'Ready'}]}