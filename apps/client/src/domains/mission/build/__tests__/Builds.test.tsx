import { expect, open, test } from "nsh/test";
import viewed from "~/fixtures/protocol/build/preview.json";
import approve from "~/fixtures/protocol/build/approve.json";
import changed from "~/fixtures/protocol/build/base-changed.json";
import preparing from "~/fixtures/protocol/build/preparing.json";
import failed from "~/fixtures/protocol/build/partial-failure.json";
import ready from "~/fixtures/protocol/build/ready.json";
import retry from "~/fixtures/protocol/build/retry.json";
import stale from "~/fixtures/protocol/specify/stale-spec.json";
import { preparation, preview, specification } from "../wire";
import { uuid } from "~/domains/mission/wire";

const entry = "../testing/FixtureApp.tsx",
  id = viewed.mission_id;
const build = "http://127.0.0.1:47735/v1/missions/" + id + "/build",
  write = "POST " + build,
  repin = write + "/retry";
const previewURL = build + "-preview",
  button = "Approve Build for revision 1";
const missing = { status: 404, body: { code: "build_not_found" } };
const initial = { [build]: missing, [previewURL]: { body: viewed } };
const screen = {
  width: 1000,
  height: 2400,
  platform: "linux" as const,
  clock: {},
  reducedMotion: true,
};

test("Build decoders require full pins, exact Mission/appendix scope, bounded Markdown and explicit provenance", () => {
  const s = viewed.specification,
    c = s.content;
  expect(preview(viewed, id)).toBe(true);
  expect(preview(viewed, ready.build_id)).toBe(false);
  expect(preview({ ...viewed, projects: [viewed.projects[1]] }, id)).toBe(false);
  expect(preview({ ...viewed, projects: [viewed.projects[0], viewed.projects[0]] }, id)).toBe(
    false,
  );
  expect(
    preview({ ...viewed, projects: [{ ...viewed.projects[0], base_commit: "deadbeef" }] }, id),
  ).toBe(false);
  expect(
    preview(
      { ...viewed, projects: [{ ...viewed.projects[0], base_branch: "refs/heads/a..b" }] },
      id,
    ),
  ).toBe(false);
  for (const bad of [
    { ...s, revision: 2 ** 32 },
    { ...s, source_turn_id: undefined },
    { ...s, origin: "leader" },
    { ...s, content: { ...c, markdown: "é".repeat(24577) } },
    { ...s, content: { ...c, projects: [c.projects[0], c.projects[0]] } },
    {
      ...s,
      content: {
        ...c,
        markdown: "\n".repeat(32000) + "x",
        projects: [{ ...c.projects[0], markdown: "x".repeat(2000) }],
      },
    },
  ]) {
    expect(preview({ ...viewed, specification: bad }, id)).toBe(false);
  }
  expect(specification({ ...stale.specification, approved_revision: 2 }, id)).toBe(false);
});

test("ledger rejects foreign paths, unstable identities, missing nulls and inconsistent aggregate states", () => {
  for (const b of [preparing, failed, ready]) expect(preparation(b, id)).toBe(true);
  const row = ready.projects[0];
  for (const bad of [
    { ...row, path: null },
    { ...row, error_code: undefined },
    { ...row, project_id: "API" },
    { ...row, path: "/tmp/not-the-owned-directory" },
    { ...row, path: "/tmp/../" + row.path!.slice(1) },
    { ...row, branch: "sakti/m/elsewhere" },
    { ...row, status: "failed" },
    { ...row, status: "needs_attention", error_code: "raw message" },
  ]) {
    expect(preparation({ ...ready, projects: [bad] }, id)).toBe(false);
  }
  expect(preparation({ ...ready, projects: [row, row] }, id)).toBe(false);
  expect(preparation({ ...failed, status: "ready", error_code: null }, id)).toBe(false);
  expect(preparation({ ...ready, status: "failed", error_code: "git_failed" }, id)).toBe(false);
  expect(
    preparation({ ...failed, status: "interrupted", error_code: "host_interrupted" }, id),
  ).toBe(true);
});

for (const colorScheme of ["light", "dark"] as const) {
  test(
    "keyboard reviews and explicitly approves only the displayed pins (" + colorScheme + ")",
    async () => {
      const writes: string[] = [];
      const app = await open(entry, {
        ...screen,
        colorScheme,
        network: {
          ...initial,
          [write]: (req) => {
            writes.push(req.body!);
            return { status: 202, body: preparing };
          },
        },
      });
      await app.waitFor(button);
      expect(app.texts()).toContain(viewed.specification.content.markdown);
      for (const p of viewed.projects) {
        expect(app.texts()).toContain(p.name);
        expect(app.texts()).toContain(p.base_commit);
      }
      expect(app.texts()).toContain(viewed.specification.content.projects[0].markdown);
      expect(writes.length).toBe(0);
      await app.keyboard.press("tab");
      await app.keyboard.press("enter");
      await app.waitFor("Preparing worktrees");
      expect(writes.length).toBe(1);
      const body = JSON.parse(writes[0]);
      expect(uuid(body.request_id)).toBe(true);
      expect(body).toEqual({ ...approve, request_id: body.request_id });
    },
  );
}

test("changed tips need a new review and second explicit approval; nothing silently repins", async () => {
  const updated = changed.preview.projects.map((p, i) =>
    i ? p : { ...p, base_commit: "c".repeat(40) },
  );
  const writes: string[] = [];
  const app = await open(entry, {
    ...screen,
    network: {
      ...initial,
      [write]: (req) => {
        writes.push(req.body!);
        return writes.length === 1
          ? {
              status: 409,
              body: { ...changed, preview: { ...changed.preview, projects: updated } },
            }
          : {
              status: 202,
              body: {
                ...preparing,
                projects: preparing.projects.map((p, i) => ({
                  ...p,
                  base_commit: updated[i].base_commit,
                })),
              },
            };
      },
    },
  });
  await app.waitFor(button);
  await app.press(button);
  await app.waitFor("Review updated preview");
  expect(app.enabled(button)).toBe(false);
  expect(writes.length).toBe(1);
  await app.press("Review updated preview");
  await app.waitFor(updated[0].base_commit);
  expect(writes.length).toBe(1);
  await app.press(button);
  await app.waitFor("Preparing worktrees");
  expect(JSON.parse(writes[0]).projects).toEqual(viewed.projects);
  expect(JSON.parse(writes[1]).projects).toEqual(updated);
  expect(JSON.parse(writes[0]).request_id === JSON.parse(writes[1]).request_id).toBe(false);
});

test("stale approval or a deleted ref requires correction, not an alternate base", async () => {
  const newer = {
    ...stale,
    specification: {
      ...stale.specification,
      current: { ...stale.specification.current, revision: 2 },
    },
  };
  let count = 0;
  const app = await open(entry, {
    ...screen,
    network: {
      ...initial,
      [previewURL]: () =>
        ++count === 1 ? { body: viewed } : { status: 422, body: { code: "base_unavailable" } },
      [write]: { status: 409, body: newer },
    },
  });
  await app.waitFor(button);
  await app.press(button);
  await app.waitFor(
    "The current specification is revision 2. Review and approve the current revision in Specify.",
  );
  expect(app.texts().includes(button)).toBe(false);
  await app.press("Refresh worktree status");
  await app.waitFor("A reviewed base branch is unavailable. Restore it before refreshing.");
  expect(app.requests().filter((r) => r.method === "POST").length).toBe(1);
});

test("a lost reply reuses the same approval bytes; a malformed success cannot authorize new pins", async () => {
  const writes: string[] = [];
  const app = await open(entry, {
    ...screen,
    network: {
      ...initial,
      [write]: (req) => {
        writes.push(req.body!);
        return writes.length === 1
          ? { status: 202, body: { ...preparing, specification_revision: 2 } }
          : { status: 200, body: ready };
      },
    },
  });
  await app.waitFor(button);
  await app.press(button);
  await app.waitFor("Resend same request");
  expect(app.enabled(button)).toBe(false);
  await app.press("Resend same request");
  await app.waitFor("Worktrees ready");
  expect(writes.length).toBe(2);
  expect(writes[1]).toBe(writes[0]);
});

test("partial failure keeps a ready member; retry and replay address the same Build", async () => {
  const writes: string[] = [];
  const app = await open(entry, {
    ...screen,
    network: {
      [build]: { body: failed },
      [repin]: (req) => {
        writes.push(req.body!);
        return writes.length === 1 ? { error: "lost reply" } : { status: 200, body: ready };
      },
    },
  });
  await app.waitFor("Preparation failed");
  expect(app.texts()).toContain(failed.projects[0].path!);
  expect(app.texts()).toContain("Ready");
  expect(app.texts()).toContain("Git could not prepare the worktree.");
  await app.press("Retry remaining worktrees");
  await app.waitFor("Resend same request");
  expect(app.enabled("Retry remaining worktrees")).toBe(false);
  await app.press("Resend same request");
  await app.waitFor("Worktrees ready");
  expect(writes.length).toBe(2);
  expect(writes[1]).toBe(writes[0]);
  const body = JSON.parse(writes[0]);
  expect(uuid(body.request_id)).toBe(true);
  expect(body).toEqual({ ...retry, request_id: body.request_id });
  expect(app.requests().some((r) => r.url === previewURL)).toBe(false);
});

test("an interrupted or changed worktree remains visible without any destructive action", async () => {
  const p = failed.projects[1];
  const state = {
    ...failed,
    status: "interrupted",
    error_code: "host_interrupted",
    projects: [
      failed.projects[0],
      {
        ...p,
        path: ready.projects[1].path,
        status: "needs_attention",
        error_code: "worktree_changed",
      },
    ],
  };
  const app = await open(entry, { ...screen, network: { [build]: { body: state } } });
  await app.waitFor("Preparation interrupted");
  expect(app.texts()).toContain("Needs attention");
  expect(app.texts()).toContain(
    "Inspect this worktree before retrying. Nothing will be reset or deleted here.",
  );
  expect(app.texts()).toContain(ready.projects[1].path);
  expect(app.texts()).toContain("Retry remaining worktrees");
  expect(app.requests().filter((r) => r.method !== "GET").length).toBe(0);
});

test("polls only the recorded Build; reopening reloads progress without issuing a POST", async () => {
  let reads = 0;
  const app = await open(entry, {
    ...screen,
    network: { [build]: () => ({ body: ++reads < 3 ? preparing : ready }) },
  });
  await app.waitFor("Preparing worktrees");
  await app.wait(1100);
  expect(reads).toBe(2);
  await app.press("Leave Mission");
  await app.waitFor("Reopen Mission");
  await app.wait(3000);
  expect(reads).toBe(2);
  await app.press("Reopen Mission");
  await app.waitFor("Worktrees ready");
  expect(app.requests().filter((r) => r.method !== "GET").length).toBe(0);
});
