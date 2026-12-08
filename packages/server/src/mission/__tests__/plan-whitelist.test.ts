import { describe, expect, it } from "vite-plus/test";

import {
  buildPermissionRejectOutcome,
  evaluatePhasePermission,
  evaluatePlanPermission,
  isPlanEditablePath,
} from "../plan-whitelist.ts";

describe("isPlanEditablePath", () => {
  const root = "/workspace/repo";

  it("allows onboarding and planning Markdown docs at root, docs/, and .agents/", () => {
    expect(isPlanEditablePath("AGENTS.md", root)).toBe(true);
    expect(isPlanEditablePath(`${root}/AGENTS.md`, root)).toBe(true);
    expect(isPlanEditablePath("CLAUDE.md", root)).toBe(true);
    expect(isPlanEditablePath("PRODUCT.md", root)).toBe(true);
    expect(isPlanEditablePath("DESIGN.md", root)).toBe(true);
    expect(isPlanEditablePath("GLOSSARY.md", root)).toBe(true);
    expect(isPlanEditablePath("README.md", root)).toBe(true);
    expect(isPlanEditablePath(".agents/references/HANDOFF.md", root)).toBe(true);
    expect(isPlanEditablePath(".agents/scripts.json", root)).toBe(true);
    expect(isPlanEditablePath(".agents/rules/style.md", root)).toBe(true);
    expect(isPlanEditablePath(`${root}/.agents/skills/ui-sdk/SKILL.md`, root)).toBe(true);
    expect(isPlanEditablePath("docs/adr/0003-profile-sync-and-harness-handoff.md", root)).toBe(
      true,
    );
  });

  it("rejects .git, source files, nested code Markdown, and path traversal", () => {
    expect(isPlanEditablePath(".git/config", root)).toBe(false);
    expect(isPlanEditablePath("packages/server/src/index.ts", root)).toBe(false);
    expect(isPlanEditablePath("apps/desktop/src/app.tsx", root)).toBe(false);
    expect(isPlanEditablePath("apps/desktop/README.md", root)).toBe(false);
    expect(isPlanEditablePath("package.json", root)).toBe(false);
    expect(isPlanEditablePath("../outside/AGENTS.md", root)).toBe(false);
  });
});

describe("evaluatePlanPermission", () => {
  const root = "/workspace/repo";

  it("allows auto-approval for whitelisted doc edits and read-only commands", () => {
    expect(
      evaluatePlanPermission({
        params: {
          toolCall: {
            kind: "edit",
            locations: [{ path: `${root}/PRODUCT.md` }],
            toolName: "edit",
          },
        },
        projectRoot: root,
      }),
    ).toStrictEqual({ allowAutoApprove: true });

    expect(
      evaluatePlanPermission({
        params: { toolCall: { kind: "execute", toolName: "bash" } },
        projectRoot: root,
        title: "Running ls",
      }),
    ).toStrictEqual({ allowAutoApprove: true });
  });

  it("blocks full-access auto-approval and emits warnings for non-whitelisted edits and mutating shell commands", () => {
    const blockedCodeEdit = evaluatePlanPermission({
      knownRawInput: { filePath: `${root}/packages/server/src/hub/chat-hub.ts` },
      params: { toolCall: { kind: "edit", toolName: "edit" } },
      projectRoot: root,
    });
    expect(blockedCodeEdit.allowAutoApprove).toBe(false);
    expect(blockedCodeEdit.warning).toContain("Plan workspace whitelist restriction");

    const blockedGitEdit = evaluatePlanPermission({
      params: {
        toolCall: {
          kind: "edit",
          locations: [{ path: `${root}/.git/config` }],
          toolName: "write",
        },
      },
      projectRoot: root,
    });
    expect(blockedGitEdit.allowAutoApprove).toBe(false);
    expect(blockedGitEdit.warning).toContain(".git/config");

    const blockedShell = evaluatePlanPermission({
      knownRawInput: { command: "git rm .gemini/skills/ripwire/SKILL.md" },
      params: { toolCall: { kind: "execute", toolName: "bash" } },
      projectRoot: root,
    });
    expect(blockedShell.allowAutoApprove).toBe(false);
    expect(blockedShell.warning).toContain("Plan workspace whitelist guard");
  });
});

describe("evaluatePhasePermission", () => {
  const root = "/workspace/repo";

  it("allows Specify to write Markdown spec/ticket files inside .agents/missions/<slug>/", () => {
    const slug = "my-mission";
    for (const specPath of [
      `${root}/.agents/missions/${slug}/spec.md`,
      `${root}/.agents/missions/${slug}/Plan.md`,
      `${root}/.agents/missions/${slug}/tickets/01-db.md`,
      `.agents/missions/${slug}/README.md`,
    ]) {
      expect(
        evaluatePhasePermission({
          knownRawInput: { filePath: specPath },
          missionSlug: slug,
          params: { toolCall: { kind: "edit", toolName: "edit" } },
          policyMode: "specify",
          projectRoot: root,
        }),
      ).toStrictEqual({ allowAutoApprove: true });
    }
  });

  it("blocks Specify file mutations outside its own spec directory", () => {
    const slug = "my-mission";
    const blocked = [
      `${root}/packages/server/src/index.ts`,
      `${root}/.agents/scripts.json`,
      `${root}/.agents/missions/other-mission/spec.md`,
      `${root}/.agents/missions/${slug}/notes.txt`,
    ];
    for (const targetPath of blocked) {
      const decision = evaluatePhasePermission({
        knownRawInput: { filePath: targetPath },
        missionSlug: slug,
        params: { toolCall: { kind: "edit", toolName: "edit" } },
        policyMode: "specify",
        projectRoot: root,
      });
      expect(decision.allowAutoApprove).toBe(false);
      expect(decision.reject).toBeUndefined();
      expect(decision.warning).toContain("Specify phase guard");
      expect(decision.warning).toContain(`.agents/missions/${slug}/`);
      expect(decision.warning).toContain("transition_mission");
    }
  });

  it("blocks Specify file mutations when the Mission slug or target paths are unknown", () => {
    const noSlug = evaluatePhasePermission({
      knownRawInput: { filePath: `${root}/.agents/missions/my-mission/spec.md` },
      params: { toolCall: { kind: "edit", toolName: "edit" } },
      policyMode: "specify",
      projectRoot: root,
    });
    expect(noSlug.allowAutoApprove).toBe(false);
    expect(noSlug.warning).toContain(".agents/missions/<slug>/");

    const noPaths = evaluatePhasePermission({
      missionSlug: "my-mission",
      params: { toolCall: { kind: "edit", toolName: "edit" } },
      policyMode: "specify",
      projectRoot: root,
    });
    expect(noPaths.allowAutoApprove).toBe(false);
    expect(noPaths.warning).toContain("transition_mission");
  });

  it("keeps Specify shell guard behavior for mutating commands", () => {
    const decision = evaluatePhasePermission({
      knownRawInput: { command: "git commit -m 'spec'" },
      missionSlug: "my-mission",
      params: { toolCall: { kind: "execute", toolName: "bash" } },
      policyMode: "specify",
      projectRoot: root,
    });
    expect(decision.allowAutoApprove).toBe(false);
    expect(decision.warning).toContain(".agents/missions/my-mission/");
  });

  it("auto-rejects file edits and mutating shell commands on verify while keeping tests/reads runnable", () => {
    const editDecision = evaluatePhasePermission({
      knownRawInput: { filePath: `${root}/packages/server/src/index.ts` },
      params: { toolCall: { kind: "edit", toolName: "edit" } },
      policyMode: "verify",
      projectRoot: root,
    });
    expect(editDecision.allowAutoApprove).toBe(false);
    expect(editDecision.reject).toBe(true);
    expect(editDecision.warning).toContain("Verify phase is read-only");

    const commitDecision = evaluatePhasePermission({
      knownRawInput: { command: "git commit -m 'fix'" },
      params: { toolCall: { kind: "execute", toolName: "bash" } },
      policyMode: "verify",
      projectRoot: root,
    });
    expect(commitDecision.reject).toBe(true);

    const testCheckDecision = evaluatePhasePermission({
      knownRawInput: { command: "pnpm typecheck && pnpm test" },
      params: { toolCall: { kind: "execute", toolName: "bash" } },
      policyMode: "verify",
      projectRoot: root,
    });
    expect(testCheckDecision).toStrictEqual({ allowAutoApprove: true });
  });

  it("allows file edits and git merge/commit during unrestricted build and conflict recovery", () => {
    expect(
      evaluatePhasePermission({
        knownRawInput: { filePath: `${root}/packages/server/src/index.ts` },
        params: { toolCall: { kind: "edit", toolName: "edit" } },
        policyMode: "unrestricted",
        projectRoot: root,
      }),
    ).toStrictEqual({ allowAutoApprove: true });

    expect(
      evaluatePhasePermission({
        knownRawInput: { command: "git merge main && git commit -m 'resolve'" },
        params: { toolCall: { kind: "execute", toolName: "bash" } },
        policyMode: "unrestricted",
        projectRoot: root,
      }),
    ).toStrictEqual({ allowAutoApprove: true });
  });

  it("builds ACP reject outcomes cleanly from permission options", () => {
    expect(
      buildPermissionRejectOutcome([
        { kind: "allow_once", optionId: "allow_once" },
        { kind: "reject_once", optionId: "reject_once" },
      ]),
    ).toStrictEqual({ outcome: { optionId: "reject_once", outcome: "selected" } });

    expect(buildPermissionRejectOutcome([{ optionId: "allow_once" }])).toStrictEqual({
      outcome: { outcome: "cancelled" },
    });
  });
});
