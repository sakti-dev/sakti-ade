Apply disjoint exact replacements atomically.

Try hashline_edit first when read returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer apply_patch if you are an OpenAI model. Otherwise, prefer edit for exact text replacement. Each old_text must occur exactly once in the original.

{path:'README.md',edits:[{old_text:'Draft',new_text:'Ready'}]}