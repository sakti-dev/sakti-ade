import type { WorkspaceUsageEvent } from "../protocol.ts";

/**
 * Orca-style `AcpContextTimeline`: coalesces ACP `usage_update` frames into
 * deduplicated `workspace.usage` events and owns the `/compact` usage rules.
 *
 * - Duplicate frames (same used + size) are swallowed; only real changes reach
 *   the wire (handlers return the changed usage, or null when nothing moved).
 * - A missing/null `size` inherits the last known size, so the context window
 *   survives `session/load` reattach frames that omit it.
 * - When the dialect sets `compactionUsageIsStale` (Ticket 05, `agy`), frames
 *   arriving while a `/compact` runs are pre-compaction summarization noise:
 *   they are dropped, and a successful compaction resets `used` to unknown
 *   while keeping `size`. Cancelled/failed compactions keep prior usage.
 */

export interface AcpContextUsage {
  readonly used: number | null;
  readonly size: number | null;
}

export type CompactionOutcome = "completed" | "cancelled" | "failed";

export interface AcpContextTimelineOptions {
  /**
   * Dialect hook: `true` when pre-compaction `usage_update` frames are stale
   * during `/compact` (Antigravity). Defaults to `false` (`vibe-acp`), where
   * compaction-time frames already carry the fresh post-compaction usage.
   */
  readonly compactionUsageIsStale?: boolean;
}

const asMetric = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) && value >= 0
    ? value
    : null;

export class AcpContextTimeline {
  private readonly compactionUsageIsStale: boolean;

  private lastEmitted: AcpContextUsage | null = null;
  private absorbing = false;

  constructor(options: AcpContextTimelineOptions = {}) {
    this.compactionUsageIsStale = options.compactionUsageIsStale === true;
  }

  /**
   * Ingests one raw ACP `usage_update` frame payload; returns the new coalesced
   * usage when it changed (the caller emits `workspace.usage`), else null.
   */
  handleUsageUpdate(update: {
    readonly used?: unknown;
    readonly size?: unknown;
  }): AcpContextUsage | null {
    if (this.absorbing && this.compactionUsageIsStale) {
      // Pre-compaction summarization spike: stale by definition.
      return null;
    }
    const used = asMetric(update.used);
    // A frame without a size keeps the last known window size so reattach
    // frames that omit it never blank the context readout.
    const size = asMetric(update.size) ?? this.lastEmitted?.size ?? null;
    return this.emitIfChanged({ used, size });
  }

  /** Marks the start of an `absorbCompaction` (`/compact`) turn. */
  beginCompaction(): void {
    this.absorbing = true;
  }

  /**
   * Settles a `/compact` turn. On success with `compactionUsageIsStale`, the
   * stale pre-compaction usage is discarded (`used` unknown, `size` kept);
   * cancelled/failed compactions keep the prior usage untouched. Returns the
   * changed usage to emit, if any.
   */
  endCompaction(outcome: CompactionOutcome): AcpContextUsage | null {
    const wasAbsorbing = this.absorbing;
    this.absorbing = false;
    if (
      !wasAbsorbing ||
      outcome !== "completed" ||
      !this.compactionUsageIsStale
    ) {
      return null;
    }
    const size = this.lastEmitted?.size ?? null;
    return this.emitIfChanged({ used: null, size });
  }

  /** Last coalesced usage for reconnect replays; null before any frame. */
  snapshot(): AcpContextUsage | null {
    return this.lastEmitted;
  }

  private emitIfChanged(usage: AcpContextUsage): AcpContextUsage | null {
    const last = this.lastEmitted;
    if (last !== null && last.used === usage.used && last.size === usage.size) {
      return null;
    }
    this.lastEmitted = usage;
    return usage;
  }
}

/** Maps a coalesced snapshot onto the wire event for one workspace. */
export const toUsageEvent = (
  workspaceId: string,
  usage: AcpContextUsage
): WorkspaceUsageEvent => ({
  type: "workspace.usage",
  workspaceId,
  used: usage.used,
  size: usage.size,
});
