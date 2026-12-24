import { expect, open, test } from "nsh/test";

test("Mission scripts stay pinned in the terminal list while manual shells can close", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.keyboard.press("ctrl+`");
  await app.waitFor("label:Focus split App + Logs");
  await app.waitFor("label:Focus script test");
  expect(app.shows("label:Focus script app")).toBe(false);
  expect(app.shows("label:Focus script logs")).toBe(false);
  expect(app.shows("label:Run app")).toBe(false);
  expect(app.shows("label:Stop app")).toBe(false);
  expect(app.requests().every((request) => request.method === "GET")).toBe(true);
  await app.press("label:Scripts");
  await app.waitFor("Sakti can’t access the Project checkout.");
  await app.waitFor("label:Run app");
  await app.press("label:Open App + Logs split");
  expect(app.shows("label:Scripts in App + Logs")).toBe(false);
  expect(app.shows("label:Open script app")).toBe(true);
  expect(app.shows("label:Open script logs")).toBe(true);
  expect(app.shows("label:Run App + Logs in split terminals")).toBe(false);
  await app.press("label:Run app");
  await app.press("label:Run logs");
  await app.waitFor("label:Focus split App + Logs");
  await app.waitFor("label:Stop app");
  await app.waitFor("label:Stop logs");
  await app.press("label:Stop app");
  await app.waitFor("label:Rerun app");
  expect(app.shows("label:Stop logs")).toBe(true);
  await app.press("label:New terminal");
  await app.waitFor("label:Close Local shell");
  await app.press("label:Close Local shell");
  await app.waitFor("label:Close Local shell", { state: "gone" });
  await app.press("label:Focus split App + Logs");
  await app.waitFor("label:Rerun app");
  expect(app.shows("label:Close app")).toBe(false);
  await app.press("label:Rerun app");
  await app.waitFor("label:Restart app");
  await app.press("label:Inbox");
  expect(app.shows("label:Restart app")).toBe(false);
  expect(app.shows("label:Focus split App + Logs")).toBe(true);
});

test("Mission Git opens both Worker diffs from a single file row", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Update release status");
  await app.press("label:Git");
  const file = "label:Desktop / src/release.ts";
  await app.waitFor(file);
  expect(app.count(file)).toBe(1);
  expect(app.shows("2 Workers")).toBe(true);
  expect(app.shows("Sample changes")).toBe(false);
  await app.press(file);
  await app.waitFor("role:tab[Diff: Desktop / src/release.ts]");
  await app.waitFor("label:Desktop implementation · Staged");
  await app.waitFor("label:Release smoke tests · Unstaged");
  await app.waitFor("text:release-v2");
  await app.waitFor("text:release-smoke-v2");
  await app.press("label:View all changes");
  await app.waitFor("role:tab[All Mission changes]");
  await app.press("label:Show changes for Desktop / src/release.ts");
  await app.waitFor("label:Release smoke tests · Unstaged");

  await app.press("label:Inbox");
  await app.press("label:Fix the export crash");
  await app.press("label:Git");
  await app.waitFor("label:API / README.md");
  expect(app.shows(file)).toBe(false);
  expect(app.shows("role:tab[Diff: Desktop / src/release.ts]")).toBe(false);
});

test("Files follows the selected Mission and keeps a ready project accessible", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Update release status");
  await app.press("label:Files");
  await app.waitFor("role:tree[Desktop files]");
  expect(app.shows("Sample files")).toBe(false);
  await app.press("role:tab[API worktree]");
  await app.waitFor("This project’s worktree needs attention.");
  expect(app.shows("role:treeitem[status.txt]")).toBe(false);
  await app.press("role:tab[Desktop worktree]");
  await app.press("role:treeitem[status.txt] >> text:status.txt");
  await app.waitFor("role:tab[Desktop / status.txt]");
  await app.waitFor("text:v2");

  await app.press("label:Inbox");
  await app.press("label:Fix the export crash");
  await app.press("label:Files");
  await app.waitFor("role:treeitem[README.md]");
  expect(app.shows("role:treeitem[status.txt]")).toBe(false);
  expect(app.shows("role:tab[Desktop / status.txt]")).toBe(false);
});

test("Context shows the active session and preserves the Worker draft", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1000,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Fix the export crash");
  await app.waitFor("Orchestration");
  await app.press("label:Open Worker: API implementation");
  await app.waitFor("label:Message Worker");
  await app.type("label:Message Worker", "Keep this Worker draft.");
  await app.hover("label:Context usage");
  await app.waitFor("Context window");
  await app.waitFor("4.2K / 200K");
  await app.hover("View details");
  await app.wait(300);
  expect(app.shows("View details")).toBe(true);
  expect(app.shows("API implementation context")).toBe(false);
  await app.keyboard.press("escape");
  expect(app.shows("View details")).toBe(false);
  expect(app.value("label:Message Worker")).toBe("Keep this Worker draft.");
  await app.press("label:Context usage");
  await app.waitFor("View details");
  await app.press("View details");
  await app.waitFor("API implementation context");
  await app.waitFor("Apply the export cancellation fix in the API worktree.");
  await app.waitFor("Latest input tokens");
  await app.press("label:Runtime input and tools");
  await app.waitFor("label:read_file");
  await app.press("label:read_file");
  expect(app.texts().some((text) => text.includes('"path": "src/export.ts"'))).toBe(true);
  await app.press("label:read_file");
  await app.press("Load more tool calls");
  await app.waitFor("label:verify_export");

  await app.press("label:Prompt breakdown >> API / docs/export-cancellation.md");
  await app.waitFor("Return the cancellation response after stopping the export job.");
  await app.press("role:tab[Worker: API implementation]");
  await app.waitFor("API implementation context");
  await app.press("role:tab[Chat]");
  await app.waitFor("Leader context");
  await app.waitFor("Use the approved Mission brief to guide the Leader turn.");
  expect(app.shows("Apply the export cancellation fix in the API worktree.")).toBe(false);
  await app.press("Back to chat");
  await app.press("role:tab[Worker: API implementation]");
  expect(app.value("label:Message Worker")).toBe("Keep this Worker draft.");
});

test("In Review and Done can message the Leader from the shared composer", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1000,
    platform: "linux",
    reducedMotion: true,
  });
  for (const [mission, phase] of [
    ["Ship the CLI update", "In Review"],
    ["Publish release notes", "Done"],
  ]) {
    if (phase === "Done") await app.press("label:Done");
    await app.press("label:" + mission);
    await app.waitFor("Mission · " + phase);
    await app.waitUntil(() => app.enabled("label:Message Leader"));
    await app.type("label:Message Leader", "Summarize what changed.");
    await app.press("id:composer-send");
    await app.waitFor("Your feedback is in our conversation. The approved Build has not changed.");
    expect(app.shows("Mission · " + phase)).toBe(true);
    await app.press("id:mission-composer-dock >> label:Context usage");
    await app.waitFor("View details");
    await app.press("View details");
    await app.waitFor("Leader context");
    await app.press("Back to chat");
  }
});

test("Worker composer switches between Stop and queued Steer", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1000,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Fix the export crash");
  await app.waitFor("Orchestration");
  await app.press("label:Open Worker: API implementation");
  const input = "label:Message Worker";
  const action = "id:composer-send";
  await app.waitFor("label:Stop Worker");
  expect(app.accessibility(action)?.label).toBe("Stop Worker");
  await app.submit(input);
  expect(app.shows("Stopped by you")).toBe(false);

  await app.type(input, "Check the cancellation path first.");
  expect(app.accessibility(action)?.label).toBe("Steer Worker");
  await app.clear(input);
  expect(app.accessibility(action)?.label).toBe("Stop Worker");
  await app.type(input, "Check the cancellation path first.");
  await app.press("label:Steer Worker");
  await app.waitFor("Check the cancellation path first.");
  expect(app.shows("Stopped by you")).toBe(false);
  await app.waitFor("label:Stop Worker");
  await app.press("label:Stop Worker");
  await app.waitFor("Stopped by you");
  await app.press("Resume Worker");
  await app.waitFor("label:Stop Worker");
});

test("Worker preview stops quietly and shows pending and applied model changes", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1000,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Fix the export crash");
  await app.waitFor("Orchestration");
  await app.press("label:Open Worker: API implementation");
  await app.waitFor("Fix the server crash when an export is cancelled.");
  expect(app.shows("3 references")).toBe(true);
  expect(app.shows("Acceptance criteria")).toBe(false);
  await app.press("label:Leader handoff");
  await app.waitFor("Acceptance criteria");
  await app.press("API / docs/export-cancellation.md");
  await app.waitFor("Return the cancellation response after stopping the export job.");
  await app.press("role:tab[Worker: API implementation]");
  await app.press("label:Leader handoff");
  await app.press("Stop Worker");
  await app.waitFor("Stopped by you");
  expect(app.shows("Help requested")).toBe(false);
  expect(app.shows("Ask Leader for help")).toBe(true);
  await app.press("Resume Worker");
  await app.press("label:Model and runtime: Codex · GPT-6 Luna Low");
  await app.press("role:tab[Codex]");
  await app.press("role:option[GPT-6 Astra]");
  await app.keyboard.press("escape");
  await app.waitFor("Model switch pending");
  await app.type("label:Message Worker", "Check the cancellation tests.");
  await app.press("id:composer-send");
  await app.waitFor("Model changed");
  expect(app.shows("Model switch pending")).toBe(false);

  await app.press("label:Model and runtime: Codex · GPT-6 Astra Low");
  await app.press("role:tab[Pi]");
  await app.press("role:option[GPT-6 Luna]");
  await app.keyboard.press("escape");
  await app.waitFor("Context handoff pending");
  await app.type("label:Message Worker", "Continue the audit in Pi.");
  await app.press("id:composer-send");
  await app.press("Handoff and send");
  await app.waitFor("Runtime handoff");
  expect(app.shows("Context handoff pending")).toBe(false);
});

test("release fixture lists runtimes in the Settings model picker", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Settings");
  await app.waitFor("label:Manage Pi");
  await app.press("label:Model and runtime: Mistral Vibe · Devstral 2");
  await app.waitFor("role:tab[Codex]");
  expect(app.shows("role:tab[Mistral Vibe]")).toBe(true);
  expect(app.shows("role:tab[Pi]")).toBe(true);
  await app.press("role:tab[Google Antigravity]");
  expect(app.enabled("role:option[Runtime default model]")).toBe(false);
  await app.press("role:tab[Codex]");
  expect(app.enabled("role:option[GPT-6 Luna]")).toBe(true);
});

test("release fixture shows Build preparation failure and recovery in the conversation", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Captain");
  await app.waitFor("Mission proposal");
  expect(app.layout("id:workspace-brand")!.x).toBe(app.layout("id:inbox-heading")!.x);
  await app.waitFor("The runtime took too long. You can send a new message.");
  await app.press("label:Update release status");
  await app.waitFor("id:mission-transcript");
  await app.waitFor("Build preparation failed");
  expect(app.shows("id:mission-header >> text:Build preparation failed")).toBe(false);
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
  await app.waitFor("The registered checkout is unavailable.");
  expect(app.shows("Technical details")).toBe(true);
  const details = app.layout("label:Technical details")!;
  const diagnose = app.layout("Diagnose with Leader")!;
  expect(diagnose.x).toBeGreaterThan(details.x + details.width);
  expect(Math.abs(diagnose.y - details.y)).toBeLessThan(10);
  expect(app.shows("Retry remaining worktrees")).toBe(false);
  await app.press("label:Technical details");
  await app.waitFor("refs/heads/main");
  await app.press("label:Hide technical details");
  expect(app.shows("refs/heads/main")).toBe(false);
  expect(app.shows("Could not sync the Mission. Retrying…")).toBe(false);
  expect(app.shows("Refresh worktree status")).toBe(false);
  await app.type("label:Message Leader", "Keep this draft");
  await app.press("Diagnose with Leader");
  await app.waitFor("Restore the registered API checkout, then I can retry preparation.");
  expect(app.shows("Keep this draft")).toBe(true);
  expect(app.shows("Build preparation failed")).toBe(true);
  expect(app.shows("Worktrees ready")).toBe(false);
  expect(app.shows("View worktrees")).toBe(false);
  expect(app.shows("id:mission-transcript")).toBe(true);
});

test("release fixture lets the Leader recover interrupted Build preparation", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Build · Preparation interrupted");
  await app.waitFor("Build preparation interrupted");
  await app.press("Diagnose with Leader");
  await app.waitFor("I restarted Build preparation.");
  await app.waitUntil(() => !app.shows("Build preparation interrupted"));
  expect(app.shows("Retry remaining worktrees")).toBe(false);
});

test("Worker release preview resolves permission inside the streamed timeline", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1050,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Worker · waiting for permission");
  await app.press("label:Open Worker: API implementation");
  await app.waitFor("Permission requested");
  await app.waitFor("label:Read 1 file, changed 1 file, 1 command awaiting approval");
  await app.waitFor("text:◇ Awaiting approval");
  expect(app.shows("label:Ran 1 command")).toBe(false);
  await app.waitFor("Allow for this session");
  await app.press("Approve once");
  await app.waitFor("label:Worked for 7s");
  await app.waitFor(
    "Permission granted. I ran the fixture generator and resumed the focused tests.",
  );
  await app.press("label:Worked for 7s");
  expect(app.shows("Permission requested")).toBe(false);
  await app.waitFor("text:✓ Approved");
});

test("Steering a Worker queues the message and dismisses its pending permission", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1050,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Worker · waiting for permission");
  await app.press("label:Open Worker: API implementation");
  await app.waitFor("Permission requested");
  await app.type("label:Message Worker", "Use the checked-in fixtures instead");
  await app.press("label:Steer Worker");
  await app.waitFor("Use the checked-in fixtures instead");
  await app.waitFor("Permission denied. I’ll continue with the checked-in fixtures.");
  await app.waitFor("I ran the focused tests in the simulated worktree.");
  expect(app.shows("Permission requested")).toBe(false);
});

test("Steering resumed Onboarding ends the permission wait and sends the follow-up once", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1050,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Onboarding · waiting for permission");
  await app.waitFor("Permission requested");
  await app.type("label:Message Onboarding agent", "Skip the generator");
  await app.press("label:Steer Onboarding agent");
  await app.waitFor("I’ll follow that direction.");
  expect(app.texts().filter((text) => text === "Skip the generator")).toHaveLength(1);
  expect(app.shows("Permission requested")).toBe(false);
  expect(app.shows("Follow-up queued")).toBe(false);
});

test("Worker permission change stays pending until the Host confirms and keeps its approval", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1050,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Worker · waiting for permission");
  await app.press("label:Open Worker: API implementation");
  await app.waitFor("Permission requested");
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  expect(app.accessibility("label:Full access")?.selected).toBe(true);
  await app.press("label:Ask for approval");
  await app.waitFor("Applying Ask for approval…");
  await app.press("label:Permissions");
  await app.waitFor("Pending · Ask for approval");
  expect(app.accessibility("label:Ask for approval")?.selected).toBe(false);
  expect(app.shows("Permission requested")).toBe(true);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows("Applying Ask for approval…"));
  await app.press("label:Permissions");
  await app.waitFor("label:Ask for approval");
  await app.waitUntil(() => app.accessibility("label:Ask for approval")?.selected === true);
  await app.keyboard.press("escape");
  await app.waitFor("Permission requested");
  expect(
    app
      .requests()
      .filter(({ method, url }) => method === "POST" && url.includes("/v1/codemode/approvals/")),
  ).toEqual([]);
});

test("Onboarding permission changes after Stop wait for the Host before they apply", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1050,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Onboarding · waiting for permission");
  await app.waitFor("Permission requested");
  await app.press("label:Stop Onboarding agent");
  await app.waitFor("label:Send");
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  await app.press("label:Full access");
  await app.waitFor("Applying Full access…");
  await app.waitUntil(() => !app.shows("Applying Full access…"));
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  await app.waitUntil(() => app.accessibility("label:Full access")?.selected === true);
  await app.keyboard.press("escape");
});

test("Leader permission picker shows the Host-confirmed Mission mode", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1000,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Ship the CLI update");
  await app.waitFor("Mission · In Review");
  await app.waitUntil(() => app.enabled("label:Message Leader"));
  await app.press("id:mission-composer-dock >> label:Permissions");
  await app.waitFor("label:Ask for approval");
  expect(app.enabled("label:Full access")).toBe(true);
  expect(app.accessibility("label:Ask for approval")?.selected).toBe(true);
  await app.press("label:Full access");
  await app.waitUntil(() => !app.shows("Applying Full access…"));
  await app.press("id:mission-composer-dock >> label:Permissions");
  await app.waitFor("label:Full access");
  await app.waitUntil(() => app.accessibility("label:Full access")?.selected === true);
  await app.keyboard.press("escape");
  await app.press("label:Inbox");
  await app.press("label:Ship the CLI update");
  await app.waitFor("Mission · In Review");
  await app.waitUntil(() => app.enabled("label:Message Leader"));
  await app.press("id:mission-composer-dock >> label:Permissions");
  await app.waitFor("label:Full access");
  await app.waitUntil(() => app.accessibility("label:Full access")?.selected === true);
  await app.keyboard.press("escape");
});

test("Captain keeps Send disabled until the Host confirms a permission change", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Captain · release planning");
  await app.waitFor("label:Message Captain");
  await app.type("id:plan-message", "Plan the release.");
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  await app.press("label:Full access");
  await app.waitFor("Applying Full access…");
  expect(app.enabled("id:composer-send")).toBe(false);
  await app.waitUntil(() => !app.shows("Applying Full access…"));
  expect(app.enabled("id:composer-send")).toBe(true);
  await app.press("id:composer-send");
  await app.waitFor("Waiting for Plan…");
});

test("release fixture shows activity details and the hover timestamp", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 1200,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Captain");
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
  await app.press("label:Read 2 files");
  await app.press("label:read · desktop/release.md");
  expect(app.shows("Read stopped before the result arrived.")).toBe(true);
  await app.press("label:read · desktop/release.md");
  await app.press("label:Thought");
  await app.waitFor("I’ll check the API and Desktop release blockers before proposing work.");
  await app.press("label:Thought");
  expect(app.shows("I’ll check the API and Desktop release blockers before proposing work.")).toBe(
    true,
  );
  await app.waitFor("label:codemode · Inspect release readiness");
  await app.press("label:read · docs/release.md");
  expect(app.shows("API release checklist")).toBe(true);
  await app.press("Worked for 2m 9s");
});

test("release fixture approves a Captain proposal through the native chat card", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Captain");
  await app.waitFor("Open proposal");
  await app.press("label:Context usage");
  await app.press("View details");
  await app.waitFor("Inspect the release checklist for API and Desktop.");
  await app.press("label:Prompt breakdown >> label:User >> nth=0");
  expect(
    app.texts().some((text) => text.includes("Help me get API and Desktop ready to ship.")),
  ).toBe(true);
  await app.press("Back to chat");
  expect(app.shows("id:proposal-approved-status")).toBe(false);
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
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  await app.press("label:Full access");
  await app.waitUntil(() => !app.shows("Applying Full access…"));
  await app.press("Create Mission");
  await app.waitFor("Mission · Specify");
  await app.waitFor("id:mission-transcript");
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  expect(app.accessibility("label:Full access")?.selected).toBe(true);
  await app.keyboard.press("escape");
  await app.waitFor(
    "I drafted the audit event schema. Please review the retention rules before we start Build.",
  );
  const files = "id:specification-checkpoint-files >> label:";
  await app.waitFor(files + "API / openspec/changes/audit-events/proposal.md");
  expect(app.shows(files + "API / openspec/changes/audit-events/specs/audit/spec.md")).toBe(true);
  await app.press(files + "Desktop / docs/audit-events-plan.md");
  await app.waitFor("Add an integration test for role changes.");
  await app.press("role:tab[Chat]");
  expect(app.shows("Open spec")).toBe(false);
  await app.press(files + "Specification");
  await app.press("Approve specification revision 1");
  await app.press("Review Build");
  await app.waitFor(
    "id:build-review-specification-files >> label:Desktop / docs/audit-events-plan.md",
  );
  expect(app.shows("Approve Build for revision 1")).toBe(true);
  await app.press("label:Captain");
  await app.waitFor("id:proposal-approved-status");
  expect(app.shows("Open Mission")).toBe(true);
});

test("release fixture opens a distinct Explore chat tab per subagent run", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1200,
    height: 950,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Captain");
  await app.waitFor("Worked for 2m 9s");
  expect(app.shows("View exploration")).toBe(false);
  await app.type("id:plan-message", "Keep this Captain draft");
  await app.press("Worked for 2m 9s");
  await app.press("label:2 subagents");
  await app.press("label:Open Explore run: API release checks");
  await app.waitFor("Inspect the API release checklist and flag blockers for Captain.");
  expect(app.shows("id:plan-message")).toBe(false);
  await app.waitFor("label:Context usage");
  await app.waitFor("text:Pi · kei/release-review");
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

test("Files lists the onboarding draft and opens it beside the onboarding chat", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Onboarding · reviewed files");
  await app.waitFor("Onboarding Ready");
  await app.press("label:Files");
  await app.waitFor("role:tree[API files]");
  const agents = "role:treeitem[.agents]";
  const guidance = "role:treeitem[AGENTS.md]";
  const docs = "role:treeitem[docs]";
  await app.waitFor(docs);
  expect(app.layout(agents)!.y).toBeLessThan(app.layout(docs)!.y);
  expect(app.layout(docs)!.y).toBeLessThan(app.layout(guidance)!.y);
  await app.press(agents);
  await app.waitFor("role:treeitem[sakti.json]");
  expect(app.layout("role:treeitem[hooks]")!.y).toBeLessThan(
    app.layout("role:treeitem[sakti.json]")!.y,
  );
  await app.press("role:treeitem[AGENTS.md] >> text:AGENTS.md");
  await app.waitFor("role:tab[API / AGENTS.md]");
  await app.waitFor("text:Run make check.");
  await app.press("role:tab[Chat]");
  await app.waitFor("Onboarding Ready");
});

test("Git shows onboarding changes and opens their diffs beside Chat", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Onboarding · reviewed files");
  await app.waitFor("Onboarding Ready");
  await app.press("label:Git");
  await app.press("label:API / AGENTS.md");
  await app.waitFor("role:tab[Diff: API / AGENTS.md]");
  await app.waitFor("label:Onboarding draft · Unstaged");
  await app.waitFor("text:Run make check.");
  await app.press("label:View all changes");
  await app.waitFor("role:tab[All Mission changes]");
  await app.press("label:Show changes for API / .agents/sakti.json");
  await app.waitFor("label:Onboarding draft · Untracked");
  await app.press("role:tab[Chat]");
  await app.waitFor("Onboarding Ready");
});

test("Onboarding preview shows the approved Changes card and a separate completion gate", async () => {
  const app = await open("./ReleasePreview.tsx", {
    width: 1120,
    height: 900,
    platform: "linux",
    reducedMotion: true,
  });
  await app.press("label:Scenario");
  await app.press("Onboarding · reviewed files");
  await app.waitFor("Onboarding Ready");
  await app.waitFor("label:Context usage");
  await app.waitFor("label:Model and runtime: Choose model");
  await app.press("label:Context usage");
  await app.press("View details");
  await app.press("label:Prompt breakdown >> label:Runtime input and tools >> nth=0");
  await app.waitFor("label:Pi system instructions");
  await app.waitFor("label:Prepared runtime input");
  await app.press("Back to chat");
  await app.press("label:Permissions");
  await app.waitFor("label:Accept edits");
  expect(app.accessibility("label:Accept edits")?.selected).toBe(true);
  await app.press("label:Full access");
  await app.waitFor("label:Full access", { state: "gone" });
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  await app.waitUntil(() => app.accessibility("label:Full access")?.selected === true);
  await app.keyboard.press("escape");
  await app.waitFor("id:changes-card >> text:2 files");
  expect(app.shows("id:changes-card >> text:Modified")).toBe(true);
  expect(app.shows("id:changes-card >> text:Added")).toBe(true);
  expect(app.shows("id:changes-card >> role:button[Complete]")).toBe(false);
  await app.press("label:View diff for AGENTS.md");
  await app.waitFor("Run make check.");

  await app.press("label:Scenario");
  await app.press("Onboarding · no file changes");
  await app.waitFor("Onboarding Ready");
  expect(app.shows("id:changes-card")).toBe(false);
});
