import { expect, test } from "nsh/test";

import {
  decodeLookup,
  explorationReader,
  parseExploration,
  type DetailState,
  type Exploration,
} from "~/domains/captain/explorations-api";
import { parseTurn } from "~/domains/captain/plan-api";

import running from "~/fixtures/protocol/exploration/running.json";
import completed from "~/fixtures/protocol/exploration/completed.json";
import failed from "~/fixtures/protocol/exploration/failed.json";
import interrupted from "~/fixtures/protocol/exploration/interrupted.json";
import scopedTurn from "~/fixtures/protocol/exploration/scoped-turn.json";
import unscopedTurn from "~/fixtures/protocol/exploration/unscoped-turn.json";
import legacyTurn from "~/fixtures/protocol/exploration/legacy-turn.json";
import notFound from "~/fixtures/protocol/exploration/not-found.json";
import invalidRequest from "~/fixtures/protocol/exploration/invalid-request.json";
import storeUnavailable from "~/fixtures/protocol/exploration/store-unavailable.json";
import invalidStatus from "~/fixtures/protocol/exploration/invalid-status.json";
import invalidScopeType from "~/fixtures/protocol/exploration/invalid-scope-type.json";
import invalidId from "~/fixtures/protocol/exploration/invalid-id.json";
import invalidMember from "~/fixtures/protocol/exploration/invalid-member.json";
import invalidState from "~/fixtures/protocol/exploration/invalid-state.json";
import missingFindings from "~/fixtures/protocol/exploration/missing-findings.json";

test("decodes frozen Plan links and never derives an Exploration ID from text or scope", () => {
  expect(parseTurn(scopedTurn).exploration_id).toBe(completed.exploration_id);
  expect(parseTurn(unscopedTurn).exploration_id).toBeNull();
  expect(parseTurn(legacyTurn).exploration_id).toBeNull();
  expect(
    parseTurn({ ...legacyTurn, project_scope: completed.project_scope }).exploration_id,
  ).toBeNull();
  expect(() => parseTurn({ ...scopedTurn, exploration_id: "bad" })).toThrow();
  expect(() => parseTurn({ ...unscopedTurn, exploration_id: completed.exploration_id })).toThrow();
});

test("validates every frozen Exploration fixture and status/body pairing", () => {
  const id = completed.exploration_id;
  for (const good of [running, completed, failed, interrupted]) {
    expect(decodeLookup(id, 200, good)).toEqual(good);
  }
  expect(decodeLookup(id, 404, notFound)).toBeNull();
  expect(() => decodeLookup(id, 400, invalidRequest)).toThrow("Invalid Exploration request");
  expect(() => decodeLookup(id, 503, storeUnavailable)).toThrow("Exploration store unavailable");
  expect(() => decodeLookup(id, 404, storeUnavailable)).toThrow("Unexpected Exploration response");
  expect(() => decodeLookup(completed.request_id, 200, completed)).toThrow();
  for (const bad of [
    invalidStatus,
    invalidScopeType,
    invalidId,
    invalidMember,
    invalidState,
    missingFindings,
  ]) {
    expect(() => parseExploration(bad)).toThrow();
  }
});

test("requires explicit nullable fields, canonical member order and complete pin provenance", () => {
  const [a, b] = completed.project_scope;
  const incomplete: Record<string, unknown> = { ...running };
  delete incomplete.error_project_id;
  for (const bad of [
    incomplete,
    { ...running, project_scope: [] },
    { ...running, project_scope: [b, a] },
    { ...running, project_scope: [a, a] },
    { ...completed, project_scope: [{ ...a, commit: a.commit.slice(1) }] },
    { ...running, project_scope: [{ name: a.name, project_id: a.project_id }] },
    { ...completed, findings_text: "" },
    { ...completed, project_scope: [{ ...a, commit: null }] },
    { ...interrupted, error_code: "harness_timeout" },
    { ...running, error_project_id: a.project_id },
  ])
    expect(() => parseExploration(bad)).toThrow();
  expect(
    parseExploration({ ...completed, project_scope: [{ ...a, commit: "b".repeat(64) }] }).status,
  ).toBe("completed");
});

test("polls at 500ms, retains partial data on a read failure and reconnects without starting work", async () => {
  const observations: DetailState[] = [];
  let reads = 0;
  let scheduled: (() => void) | undefined;
  const delays: number[] = [];
  const reader = explorationReader(
    completed.exploration_id,
    (state) => observations.push(state),
    async (id) => {
      expect(id).toBe(completed.exploration_id);
      if (++reads === 1) return parseExploration({ ...running, findings_text: "Partial findings" });
      if (reads === 2) throw new Error("Offline");
      return parseExploration(interrupted);
    },
    (read, delay) => {
      scheduled = read;
      delays.push(delay);
      return () => {
        scheduled = undefined;
      };
    },
  );
  await reader.refresh();
  expect(delays).toEqual([500]);
  expect(observations[0].phase).toBe("ready");
  scheduled!();
  await Promise.resolve();
  expect(observations[1]).toEqual({ phase: "error", record: observations[0].record });
  expect(observations[1].record?.findings_text).toBe("Partial findings");
  expect(scheduled).toBeUndefined();
  await reader.refresh(); // Check again: one lookup, terminal records do not schedule another.
  expect(observations[2]).toEqual({ phase: "ready", record: interrupted });
  expect(delays).toEqual([500]);
  reader.dispose();
});

test("Back cancels pending polling and suppresses a transport response arriving after abort", async () => {
  let pending: ((record: Exploration) => void) | undefined;
  let observedAbort: AbortSignal | undefined;
  const output: DetailState[] = [];
  const reader = explorationReader(
    completed.exploration_id,
    (s) => output.push(s),
    (_id, signal) => {
      observedAbort = signal;
      return new Promise<Exploration>((resolve) => {
        pending = resolve;
      });
    },
  );
  const first = reader.refresh();
  await reader.refresh(); // no duplicate in flight
  reader.dispose();
  expect(observedAbort?.aborted).toBe(true);
  pending!(parseExploration(completed));
  await first;
  expect(output).toEqual([]);

  let cancelled = false;
  const open = explorationReader(
    running.exploration_id,
    (s) => output.push(s),
    async () => parseExploration(running),
    () => () => {
      cancelled = true;
    },
  );
  await open.refresh();
  open.dispose();
  expect(cancelled).toBe(true);
  await open.refresh();
  expect(output.length).toBe(1);
});

test("unknown records are distinct from offline reads and stop polling", async () => {
  const states: DetailState[] = [];
  const reader = explorationReader(
    completed.exploration_id,
    (s) => states.push(s),
    async (id) => decodeLookup(id, 404, notFound),
    () => {
      throw new Error("unexpected poll");
    },
  );
  await reader.refresh();
  expect(states).toEqual([{ phase: "missing", record: null }]);
  reader.dispose();
});
