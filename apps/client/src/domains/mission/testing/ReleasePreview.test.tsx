import { expect, open, test } from "nsh/test";

test("release fixture opens a compact Build failure alongside the real conversation", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.waitFor("Mission proposal");
  expect(app.layout("id:workspace-brand")!.x).toBe(app.layout("id:inbox-heading")!.x);
  await app.waitFor("The runtime took too long. You can send a new message.");
  await app.press("label:Update release status");
  await app.waitFor("id:mission-transcript");
  await app.waitFor("Build needs attention");
  const workspaceHeader = app.layout("id:workspace-header")!;
  const missionHeader = app.layout("id:mission-header")!;
  const title = app.layout("id:mission-header-title")!;
  const pane = app.layout("id:workspace-main-pane")!;
  expect(app.layout("id:mission-header-divider")!.x).toBe(pane.x);
  const sidebarToggle = app.layout("id:workspace-sidebar-toggle")!;
  const brandMark = app.layout("id:workspace-brand-mark")!;
  const captain = app.layout("id:captain-entry")!;
  expect(
    Math.abs(sidebarToggle.x + sidebarToggle.width - (captain.x + captain.width)),
  ).toBeLessThan(1);
  expect(sidebarToggle.x + sidebarToggle.width).toBeLessThan(title.x);
  const terminalIcon = app.layout("id:terminal-toggle-icon")!;
  const titleInset = title.x - pane.x;
  const terminalInset = pane.x + pane.width - (terminalIcon.x + terminalIcon.width);
  expect(titleInset).toBeGreaterThan(0);
  expect(Math.abs(titleInset - terminalInset)).toBeLessThan(1);
  expect(missionHeader.y).toBeGreaterThanOrEqual(workspaceHeader.y);
  expect(missionHeader.y + missionHeader.height).toBeLessThanOrEqual(
    workspaceHeader.y + workspaceHeader.height,
  );
  await app.press("label:Hide sidebar");
  expect(app.shows("id:captain-entry")).toBe(false);
  expect(app.shows("id:workspace-brand")).toBe(false);
  expect(app.shows("id:workspace-brand-mark")).toBe(false);
  const expandToggle = app.layout("id:workspace-sidebar-toggle")!;
  expect(expandToggle.x + expandToggle.width / 2).toBe(brandMark.x + brandMark.width / 2);
  expect(app.shows("id:mission-transcript")).toBe(true);
  const expandedPane = app.layout("id:workspace-main-pane")!;
  expect(app.layout("id:mission-header-divider")!.x).toBe(expandedPane.x);
  expect(expandedPane.width).toBeGreaterThan(pane.width);
  const collapsedTitleInset = app.layout("id:mission-header-title")!.x - expandedPane.x;
  expect(Math.abs(collapsedTitleInset - titleInset)).toBeLessThan(1);
  await app.press("label:Show sidebar");
  expect(app.shows("id:captain-entry")).toBe(true);
  expect(app.shows("id:workspace-brand")).toBe(true);
  expect(app.shows("id:workspace-brand-mark")).toBe(true);
  expect(app.shows("Preparation failed")).toBe(false);
  expect(app.shows("The registered checkout is unavailable.")).toBe(false);
  await app.press("label:Build needs attention");
  await app.waitFor("The registered checkout is unavailable.");
  expect(app.shows("Technical details")).toBe(true);
  expect(app.shows("Could not sync the Mission. Retrying…")).toBe(false);
  expect(app.shows("Refresh worktree status")).toBe(false);
  await app.press("Retry remaining worktrees");
  expect(app.shows("label:Build needs attention")).toBe(false);
  expect(app.shows("Worktrees ready")).toBe(false);
  expect(app.shows("View worktrees")).toBe(false);
  expect(app.shows("id:mission-transcript")).toBe(true);
});

test("release fixture shows activity details and the hover timestamp", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1200,
    platform: "linux",
    reducedMotion: true,
  });
  await app.waitFor("Mission proposal");
  const interruptionNotices = app.texts().filter((text) => text === "Interrupted").length;
  expect(app.shows("9:07 PM")).toBe(false);
  await app.hover("label:Worked for 2m 9s");
  await app.waitFor("9:07 PM");
  await app.hover("label:Worked for 4s");
  expect(app.shows("9:07 PM")).toBe(false);
  await app.press("Worked for 2m 9s");
  expect(app.shows("Completed")).toBe(false);
  expect(app.texts().filter((text) => text === "Interrupted").length).toBe(interruptionNotices);
  await app.press("Read file · desktop/release.md");
  expect(app.texts().some((text) => text.includes('"status": "interrupted"'))).toBe(true);
  await app.press("Read file · desktop/release.md");
  await app.press("Thinking");
  await app.waitFor("I’ll check the API and Desktop release blockers before proposing work.");
  await app.press("Thinking");
  expect(app.shows("I’ll check the API and Desktop release blockers before proposing work.")).toBe(
    false,
  );
  await app.press("Read file · docs/release.md");
  expect(app.texts().some((text) => text.includes('"path": "docs/release.md"'))).toBe(true);
  await app.press("Worked for 2m 9s");
});

test("release fixture approves a Captain proposal through the native chat card", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.waitFor("Open proposal");
  expect(app.shows("main")).toBe(true);
  expect(app.shows("Revision 1")).toBe(false);
  expect(app.shows("Leader: mistral-vibe · devstral-2 · no profile")).toBe(false);
  await app.press("role:button[Open proposal]");
  await app.waitFor("Revision 1");
  await app.waitFor("Acceptance criteria");
  expect(app.shows("id:proposal-document")).toBe(true);
  expect(app.shows("id:captain-transcript")).toBe(false);
  expect(app.shows("Choose agent")).toBe(false);
  expect(app.shows("Choose runtime")).toBe(false);
  expect(app.shows("Revise proposal")).toBe(false);
  expect(app.shows("Reload proposal")).toBe(false);
  await app.press("role:tab[Captain]");
  await app.press("role:button[Open proposal]");
  expect(app.shows("id:proposal-document")).toBe(true);
  await app.press("label:Close Proposal: Add audit events");
  await app.press("Create Mission");
  await app.waitFor("Mission · Specify");
  await app.waitFor("id:mission-transcript");
  await app.waitFor(
    "I drafted the audit event schema. Please review the retention rules before we start Build.",
  );
});

test("release fixture opens a distinct Explore chat tab per subagent run", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1200,
    height: 950,
    platform: "linux",
    reducedMotion: true,
  });
  await app.waitFor("Worked for 2m 9s");
  expect(app.shows("View exploration")).toBe(false);
  await app.type("id:plan-message", "Keep this Captain draft");
  await app.press("Worked for 2m 9s");
  await app.press("label:Open Explore run: API release checks");
  await app.waitFor("Inspect the API release checklist and flag blockers for Captain.");
  expect(app.shows("id:plan-message")).toBe(false);
  await app.press("role:tab[Captain]");
  expect(app.value("id:plan-message")).toBe("Keep this Captain draft");
  await app.press("label:Open Explore run: Desktop release checks");
  await app.waitFor("Review Desktop integration risks for this release.");
  expect(app.shows("Inspect the API release checklist and flag blockers for Captain.")).toBe(false);
  await app.press("role:tab[Captain]");
  await app.press("label:Open Explore run: API release checks");
  await app.waitFor("Inspect the API release checklist and flag blockers for Captain.");
  expect(app.texts().filter((text) => text === "Explore · API release checks").length).toBe(1);
  await app.press("label:Close Explore: API release checks");
  expect(app.value("id:plan-message")).toBe("Keep this Captain draft");
  expect(app.shows("role:tab[Explore: Desktop release checks]")).toBe(true);
});
