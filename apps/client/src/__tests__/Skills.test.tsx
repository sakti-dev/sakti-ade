import { expect, open, test } from "nsh/test";

const host = "http://127.0.0.1:47735/v1";
const base = host + "/skills";
const repository = "example/skills";
const skill = {
  id: "catalog-id",
  source: repository,
  slug: "release-check",
  name: "Release check",
  installs: 243,
};
const managed = {
  id: "managed-id",
  source: repository,
  slug: skill.slug,
  name: skill.name,
  enabled: false,
};
const page = { hasMore: false, stale: false };

test("Skills settings browses and installs through the local Host", async () => {
  let installed = false;
  let enabled = false;
  const app = await open("../App.tsx", {
    network: {
      [host + "/health"]: { body: { protocol_version: 1, status: "ok" } },
      [host + "/plan"]: { body: { turns: [] } },
      [host + "/projects"]: { body: { projects: [] } },
      [base + "/managed"]: () => ({ body: { skills: installed ? [{ ...managed, enabled }] : [] } }),
      [base + "/local"]: { body: { skills: [] } },
      [base + "/catalog?page=0"]: { body: { ...page, skills: [skill] } },
      [base + "/catalog/sources?page=0"]: {
        body: {
          ...page,
          sources: [{ source: repository, skillCount: 1, totalInstalls: 243, stars: 17 }],
        },
      },
      [base + "/catalog/sources/" + repository + "?page=0"]: { body: { ...page, skills: [skill] } },
      ["POST " + base + "/managed"]: (request) => {
        expect(JSON.parse(request.body!)).toEqual({ source: repository, slug: skill.slug });
        installed = true;
        return { status: 201, body: managed };
      },
      ["PUT " + base + "/managed/" + managed.id]: (request) => {
        enabled = JSON.parse(request.body!).enabled;
        return { body: { ...managed, enabled } };
      },
    },
  });
  await app.waitFor("Local Host");
  await app.press("label:Settings");
  await app.press("label:Skills settings");
  await app.waitFor("Release check");
  await app.press("By source");
  await app.waitFor("1 skill · 243 installs · 17 stars");
  await app.press(repository);
  await app.waitFor("Release check");
  await app.press("Install");
  await app.waitFor("Installed");
  expect(enabled).toBe(false);
  await app.press("label:Enable Release check");
  await app.press("Enabled");
  await app.waitFor("label:Enable Release check");
  expect(enabled).toBe(true);
});

test("Installed skills use lockfile source groups and work during a catalog outage", async () => {
  const source = "vercel/skills";
  const imported = { ...managed, source, id: "a".repeat(64), name: "Imported skill" };
  const loose = { ...imported, id: "b".repeat(64), name: "Untracked skill", source: null };
  let enabled = false;
  const app = await open("../App.tsx", {
    network: {
      [host + "/health"]: { body: { protocol_version: 1, status: "ok" } },
      [host + "/plan"]: { body: { turns: [] } },
      [host + "/projects"]: { body: { projects: [] } },
      [base + "/managed"]: { body: { skills: [] } },
      [base + "/local"]: { body: { skills: [loose, imported] } },
      [base + "/catalog?page=0"]: { status: 503, body: { code: "catalog_unavailable" } },
      ["PUT " + base + "/local/" + imported.id]: (request) => {
        enabled = JSON.parse(request.body!).enabled;
        return { body: { ...imported, enabled } };
      },
    },
  });
  await app.waitFor("Local Host");
  await app.press("label:Settings");
  await app.press("label:Skills settings");
  await app.waitFor("Skills catalog unavailable.");
  await app.waitFor(source);
  await app.waitFor("Unknown source");
  expect(app.texts().filter((text) => text === source || text === "Unknown source")).toEqual([
    source,
    "Unknown source",
  ]);
  await app.press("label:Enable Imported skill");
  await app.press("Enabled");
  await app.waitFor("label:Enable Imported skill");
  expect(enabled).toBe(true);
  expect(app.shows("Untracked skill")).toBe(false);
});

test("The group switch updates the entire source and retries only failed skills", async () => {
  const imported = { ...managed, id: "a".repeat(64), slug: "lint", name: "Lint check" };
  const unrelated = { ...managed, id: "elsewhere", source: "another/skills" };
  const saved: [string, boolean][] = [];
  const attempted = new Set<boolean>();
  const action = "label:Toggle all skills from " + repository;
  const app = await open("../App.tsx", {
    network: {
      [host + "/health"]: { body: { protocol_version: 1, status: "ok" } },
      [host + "/plan"]: { body: { turns: [] } },
      [host + "/projects"]: { body: { projects: [] } },
      [base + "/managed"]: { body: { skills: [managed, unrelated] } },
      [base + "/local"]: { body: { skills: [imported] } },
      [base + "/catalog?page=0"]: { body: { ...page, skills: [] } },
      ["PUT " + base + "/managed/" + managed.id]: (request) => {
        const enabled = JSON.parse(request.body!).enabled;
        saved.push([managed.id, enabled]);
        return { body: { ...managed, enabled } };
      },
      ["PUT " + base + "/local/" + imported.id]: (request) => {
        const enabled = JSON.parse(request.body!).enabled;
        if (!attempted.has(enabled)) {
          attempted.add(enabled);
          return { status: 500, body: {} };
        }
        saved.push([imported.id, enabled]);
        return { body: { ...imported, enabled } };
      },
    },
  });
  await app.waitFor("Local Host");
  await app.press("label:Settings");
  await app.press("label:Skills settings");
  await app.waitFor("label:Enable Lint check");
  await app.type("label:Search installed skills", "Release check");
  expect(app.shows("label:Enable Lint check")).toBe(false);
  await app.press(action);
  await app.waitFor("Could not enable 1 of 2 skills. Use the group switch to retry.");
  await app.waitFor("1 of 2 skills enabled");
  expect(saved).toEqual([[managed.id, true]]);
  await app.press(action);
  await app.waitFor("2 of 2 skills enabled");
  await app.press(action);
  await app.waitFor("Could not disable 1 of 2 skills. Use the group switch to retry.");
  await app.waitFor("1 of 2 skills enabled");
  await app.press(action);
  await app.waitFor("0 of 2 skills enabled");
  expect(saved).toEqual([
    [managed.id, true],
    [imported.id, true],
    [managed.id, false],
    [imported.id, false],
  ]);
});
