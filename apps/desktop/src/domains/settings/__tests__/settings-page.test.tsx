import type {
  ConfigOptionDto,
  HarnessAvailabilityDto,
  ProfileDto,
  ProfileRoles,
  SettingsProfilesDto,
} from "@sakti-code/server";
import { createRouter, defineRoutes, hashHistory } from "@solidjs/router";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setServerApiConfig } from "~/shared/lib/server-api";

import { SettingsPage } from "../components/settings-page";
import {
  refreshHarnessCatalog,
  refreshProfiles,
} from "../stores/profiles-store";
import {
  memoryMode,
  setMemoryMode,
  setThemeMode,
  themeMode,
} from "../stores/settings-store";

const MODEL_OPTION: ConfigOptionDto = {
  currentValue: "mistral-large",
  id: "model",
  name: "Model",
  options: [
    {
      meta: { thinkingLevels: ["low", "medium", "high"] },
      name: "Mistral Large",
      value: "mistral-large",
    },
    { name: "Mistral Small", value: "mistral-small" },
  ],
};

const THINKING_OPTION: ConfigOptionDto = {
  id: "thinking",
  name: "Thinking",
  options: [
    { name: "low", value: "low" },
    { name: "medium", value: "medium" },
    { name: "high", value: "high" },
  ],
};

const role = (
  harnessId: string,
  modelId: string | null = null,
  thinkingLevel: string | null = null
) => ({ harnessId, modelId, thinkingLevel });

const balancedRoles = (): ProfileRoles => ({
  build: role("vibe-acp"),
  plan: role("vibe-acp"),
  review: role("vibe-acp"),
  specify: null,
});

/** In-memory server fake so CRUD assertions read real round-tripped state. */
interface FakeServer {
  activeProfileId: string;
  profiles: ProfileDto[];
  harnesses: HarnessAvailabilityDto[];
  readonly calls: string[];
}

const makeHarnesses = (): HarnessAvailabilityDto[] => [
  {
    available: true,
    binaryPath: "/home/dev/.local/bin/vibe-acp",
    binaryPathOverride: null,
    command: "vibe-acp",
    configOptions: [MODEL_OPTION, THINKING_OPTION],
    id: "vibe-acp",
    label: "Mistral Vibe",
    promptSteers: false,
    signInRequired: false,
  },
  {
    available: false,
    binaryPath: null,
    binaryPathOverride: null,
    command: "agy acp --disable-telemetry",
    configOptions: [],
    id: "antigravity",
    label: "Antigravity",
    promptSteers: true,
    reason: "Antigravity not signed in — run 'agy login'",
    signInRequired: true,
  },
];

const seedProfiles = (): ProfileDto[] => {
  const now = "2026-01-01T00:00:00.000Z";
  return [
    {
      createdAt: now,
      id: "balanced",
      isBuiltin: true,
      name: "Balanced",
      roles: balancedRoles(),
      updatedAt: now,
    },
    {
      createdAt: now,
      id: "deep",
      isBuiltin: true,
      name: "Deep",
      roles: { ...balancedRoles(), review: role("antigravity") },
      updatedAt: now,
    },
    {
      createdAt: now,
      id: "fast",
      isBuiltin: true,
      name: "Fast",
      roles: {
        build: role("antigravity"),
        plan: role("antigravity"),
        review: role("antigravity"),
        specify: null,
      },
      updatedAt: now,
    },
  ];
};

const json = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), { status });

const installFakeServer = (): FakeServer => {
  const server: FakeServer = {
    activeProfileId: "balanced",
    calls: [],
    harnesses: makeHarnesses(),
    profiles: seedProfiles(),
  };

  globalThis.fetch = vi.fn(
    async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      server.calls.push(`${method} ${new URL(url).pathname}`);
      const body =
        typeof init?.body === "string"
          ? (JSON.parse(init.body) as unknown)
          : null;

      if (url.endsWith("/settings/profiles") && method === "GET") {
        return json({
          activeProfileId: server.activeProfileId,
          profiles: server.profiles,
        } satisfies SettingsProfilesDto);
      }
      if (url.endsWith("/settings/profiles") && method === "POST") {
        const input = body as { name: string; roles: ProfileRoles };
        const now = "2026-01-02T00:00:00.000Z";
        const created: ProfileDto = {
          createdAt: now,
          id: input.name.toLowerCase().replaceAll(" ", "-"),
          isBuiltin: false,
          name: input.name,
          roles: input.roles,
          updatedAt: now,
        };
        server.profiles = [...server.profiles, created];
        return json({ profile: created }, 201);
      }
      if (url.endsWith("/settings/active-profile") && method === "POST") {
        const input = body as { profileId: string };
        server.activeProfileId = input.profileId;
        return json({
          activeProfileId: server.activeProfileId,
          profiles: server.profiles,
        } satisfies SettingsProfilesDto);
      }
      const profileMatch = /\/settings\/profiles\/([^/]+)$/u.exec(url);
      if (profileMatch !== null) {
        const profileId = decodeURIComponent(profileMatch[1] ?? "");
        if (method === "DELETE") {
          server.profiles = server.profiles.filter(
            (profile) => profile.id !== profileId
          );
          if (server.activeProfileId === profileId) {
            server.activeProfileId = server.profiles[0]?.id ?? "";
          }
          return new Response(null, { status: 204 });
        }
        if (method === "PUT") {
          const input = body as { name?: string; roles?: ProfileRoles };
          server.profiles = server.profiles.map((profile) =>
            profile.id === profileId
              ? {
                  ...profile,
                  ...(input.name === undefined ? {} : { name: input.name }),
                  ...(input.roles === undefined ? {} : { roles: input.roles }),
                }
              : profile
          );
          return json({
            profile: server.profiles.find(
              (profile) => profile.id === profileId
            ),
          });
        }
      }
      if (url.endsWith("/harnesses") && method === "GET") {
        return json({ harnesses: server.harnesses });
      }
      const discoverMatch = /\/harnesses\/([^/]+)\/discover$/u.exec(url);
      if (discoverMatch !== null && method === "POST") {
        const harnessId = decodeURIComponent(discoverMatch[1] ?? "");
        const configOptions = [MODEL_OPTION, THINKING_OPTION];
        server.harnesses = server.harnesses.map((entry) =>
          entry.id === harnessId ? { ...entry, configOptions } : entry
        );
        return json({ configOptions, harnessId });
      }
      const binaryMatch = /\/harnesses\/([^/]+)\/binary-path$/u.exec(url);
      if (binaryMatch !== null && method === "PUT") {
        const harnessId = decodeURIComponent(binaryMatch[1] ?? "");
        const input = body as { binaryPath: string | null };
        server.harnesses = server.harnesses.map((entry) =>
          entry.id === harnessId
            ? { ...entry, binaryPathOverride: input.binaryPath }
            : entry
        );
        return json({ harnesses: server.harnesses });
      }
      return json({ error: "not found" }, 404);
    }
  ) as unknown as typeof fetch;

  return server;
};

const SettingsRoute = () => {
  const Router = createRouter({
    history: hashHistory(),
    routes: defineRoutes([
      { component: () => <p>Workspace</p>, path: "/" },
      { component: () => <SettingsPage />, path: "/settings" },
    ]),
  });
  return <Router />;
};

const renderPage = async () => {
  window.location.hash = "#/settings";
  render(() => <SettingsRoute />);
  await refreshProfiles();
  await refreshHarnessCatalog();
  flush();
};

const openTab = async (name: string): Promise<void> => {
  await fireEvent.click(screen.getByRole("tab", { name }));
  flush();
};

describe(SettingsPage, () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    installFakeServer();
    setServerApiConfig({ baseUrl: "http://127.0.0.1:4000", token: "tok" });
    setMemoryMode("standard");
    setThemeMode("dark");
    flush();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    setServerApiConfig(null);
    window.location.hash = "";
  });

  it("opens on General with the theme picker and a disabled Observational Memory", async () => {
    await renderPage();

    expect(screen.getByRole("tab", { name: "General" })).toBeTruthy();
    const dark = screen.getByRole("radio", {
      name: "Dark",
    }) as HTMLInputElement;
    expect(dark.checked).toBeTruthy();

    await fireEvent.click(screen.getByRole("radio", { name: "Light" }));
    flush();
    expect(themeMode()).toBe("light");

    const standard = screen.getByRole("radio", {
      name: "Standard Memory",
    }) as HTMLInputElement;
    const observational = screen.getByRole("radio", {
      name: "Observational Memory",
    }) as HTMLInputElement;
    expect(standard.checked).toBeTruthy();
    // Runtime stays on Standard Memory; the toggle is visible but disabled.
    expect(observational.disabled).toBeTruthy();
    expect(screen.getByTestId("soon-observational").textContent).toContain(
      "Soon"
    );

    await fireEvent.click(observational);
    flush();
    expect(memoryMode()).toBe("standard");
  });

  it("lists profiles, switches the active one, and renders the four-role matrix", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Profiles");

    expect(screen.getByText("Balanced")).toBeTruthy();
    expect(screen.getByText("Deep")).toBeTruthy();
    expect(screen.getByText("Fast")).toBeTruthy();

    // Active profile matrix: Plan, Specify (inherits), Build, Review.
    for (const label of ["Plan", "Specify", "Build", "Adversarial Review"]) {
      expect(screen.getByLabelText(`${label} harness`)).toBeTruthy();
      expect(screen.getByLabelText(`${label} model`)).toBeTruthy();
      expect(screen.getByLabelText(`${label} thinking`)).toBeTruthy();
    }

    // Unprobed roles fall back to "Harness default" plus discovered models.
    const planModel = screen.getByLabelText("Plan model") as HTMLSelectElement;
    expect(planModel.options[0]?.textContent).toBe("Harness default");
    expect(
      [...planModel.options].map((option) => option.textContent)
    ).toContain("Mistral Large");

    // Unset `specify` inherits `plan`.
    const specifyHarness = screen.getByLabelText(
      "Specify harness"
    ) as HTMLSelectElement;
    expect(specifyHarness.value).toBe("");
    expect(specifyHarness.options[0]?.textContent).toBe("Inherit Plan");

    // A role edit round-trips through PUT /settings/profiles/:id.
    await fireEvent.change(planModel, { target: { value: "mistral-small" } });
    await waitFor(() => {
      expect(server.calls).toContain("PUT /settings/profiles/balanced");
    });
    await waitFor(() => {
      expect(planModel.value).toBe("mistral-small");
    });
    const balanced = server.profiles.find(
      (profile) => profile.id === "balanced"
    );
    expect(balanced?.roles.plan.modelId).toBe("mistral-small");

    // Switching the role's harness clears the previous harness's model/thinking.
    const planHarness = screen.getByLabelText(
      "Plan harness"
    ) as HTMLSelectElement;
    await fireEvent.change(planHarness, { target: { value: "antigravity" } });
    await waitFor(() => {
      const updated = server.profiles.find(
        (profile) => profile.id === "balanced"
      );
      expect(updated?.roles.plan.harnessId).toBe("antigravity");
      expect(updated?.roles.plan.modelId).toBeNull();
      expect(updated?.roles.plan.thinkingLevel).toBeNull();
    });

    // Selecting another profile moves the active pointer.
    await fireEvent.click(screen.getByTestId("profile-select-deep"));
    await waitFor(() => {
      expect(server.activeProfileId).toBe("deep");
    });
  });

  it("creates, duplicates, and deletes profiles", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Profiles");

    await fireEvent.input(screen.getByLabelText("New profile name"), {
      target: { value: "Focus" },
    });
    await fireEvent.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => {
      expect(server.calls).toContain("POST /settings/profiles");
    });
    await waitFor(() => {
      expect(screen.getByTestId("profile-select-focus")).toBeTruthy();
    });

    // Duplicate copies the profile currently shown in the role matrix (the
    // active one), which is still Balanced.
    await fireEvent.click(screen.getByRole("button", { name: "Duplicate" }));
    await waitFor(() => {
      expect(screen.getByTestId("profile-select-balanced-copy")).toBeTruthy();
    });

    await fireEvent.click(screen.getByRole("button", { name: "Delete Focus" }));
    await waitFor(() => {
      expect(screen.queryByTestId("profile-select-focus")).toBeNull();
    });
    expect(server.calls).toContain("DELETE /settings/profiles/focus");
  });

  it("shows harness status, saves binary overrides, and refreshes models", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Harnesses");

    const vibeCard = screen.getByTestId("harness-card-vibe-acp");
    expect(within(vibeCard).getByText("Mistral Vibe")).toBeTruthy();
    expect(within(vibeCard).getByText("Available")).toBeTruthy();
    expect(
      within(screen.getByTestId("harness-card-antigravity")).getByText(
        "Sign in required"
      )
    ).toBeTruthy();

    // Refresh Models hits POST /harnesses/:id/discover and repopulates the
    // antigravity catalog from the probed session.
    await fireEvent.click(
      screen.getByRole("button", { name: "Refresh models for Antigravity" })
    );
    await waitFor(() => {
      expect(server.calls).toContain("POST /harnesses/antigravity/discover");
    });
    await waitFor(() => {
      expect(
        within(screen.getByTestId("harness-card-antigravity")).getByText(
          "2 models discovered"
        )
      ).toBeTruthy();
    });

    await fireEvent.input(screen.getByLabelText("Mistral Vibe binary path"), {
      target: { value: "/opt/vibe/bin/vibe-acp" },
    });
    await fireEvent.click(
      screen.getByRole("button", { name: "Save Mistral Vibe binary path" })
    );
    await waitFor(() => {
      expect(server.calls).toContain("PUT /harnesses/vibe-acp/binary-path");
    });
    expect(
      server.harnesses.find((entry) => entry.id === "vibe-acp")
        ?.binaryPathOverride
    ).toBe("/opt/vibe/bin/vibe-acp");
  });
});
