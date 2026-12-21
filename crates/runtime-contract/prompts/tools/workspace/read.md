Read a page of text or identify binary data. For mutable files, text() shows the snapshot header [path#TAG] and numbered lines when available.

Offsets are 1-based; each page is at most 64 KiB. When hashline_edit is offered, use those anchors for the first edit. For literal whitespace in a fallback patch or replacement, reread just the affected lines with format: "raw", offset and limit. Never paste line numbers or the snapshot header into replacement text.

{path:'README.md'}