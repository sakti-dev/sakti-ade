---
id: 03-live-turn-control-and-acp-config
label: wayfinder:grilling
status: open
blocked_by: []
---

# Live Turn Controls, ACP Config Options, and Resume All

## Question

What are the exact server/WS protocol and composer UI contracts for Stop (`chat.cancel` → ACP `session/cancel`), live ACP `configOptions` sync (`model`, `thinking`, `mode` via `session/set_config_option`), `/compact` execution, and the interrupted-turn **Resume All** recovery toast (`workspace.resume`), while preserving a clean extension seam for future per-role agent **Profiles** (`plan` / `build` / `review`)?
