import type {
  AcpRegistryAgentDto,
  ConfigOptionDto,
  HarnessAvailabilityDto,
  HarnessVerifyResultDto,
  ProfileDto,
  ProfileRoles,
  RegisterHarnessInput,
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
  verify: role("vibe-acp"),
  specify: null,
});

/** In-memory server fake so CRUD assertions read real round-tripped state. */
interface FakeServer {
  activeProfileId: string;
  profiles: ProfileDto[];
  harnesses: HarnessAvailabilityDto[];
  registryAgents: AcpRegistryAgentDto[];
  readonly calls: string[];
  readonly urls: string[];
  readonly bodies: unknown[];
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
  {
    available: false,
    binaryPath: null,
    binaryPathOverride: null,
    command: "gemini",
    configOptions: [],
    id: "gemini",
    installable: true,
    installState: "not_installed",
    label: "Gemini CLI",
    promptSteers: false,
    reason: "gemini not found on PATH",
    signInRequired: false,
    skippedCandidates: [
      {
        blocked: true,
        path: "/usr/bin/gemini",
        reason: "version 0.1 is below the required 0.3",
      },
      {
        path: "/usr/local/bin/gemini",
        reason: "not executable",
      },
    ],
    source: "registry",
  },
];

const makeRegistryAgents = (): AcpRegistryAgentDto[] => [
  {
    description: "Qwen Code ACP adapter",
    distribution: "binary",
    id: "qwen-code",
    installState: "not_installed",
    name: "Qwen Code",
    registered: false,
    verified: true,
    version: "1.4.0",
  },
  {
    description: "Experimental community agent",
    distribution: "uvx",
    id: "zed-agent",
    installState: "not_applicable",
    name: "Zed Agent",
    registered: false,
    verified: false,
    version: "0.1.0",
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
      roles: { ...balancedRoles(), verify: role("antigravity") },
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
        verify: role("antigravity"),
        specify: null,
      },
      updatedAt: now,
    },
  ];
};

const json = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), { status });

/** Registers a registry agent: flips its `registered` flag and adds a card. */
const registerRegistryAgent = (server: FakeServer, agentId: string): void => {
  const agent = server.registryAgents.find((entry) => entry.id === agentId);
  server.registryAgents = server.registryAgents.map((entry) =>
    entry.id === agentId ? { ...entry, registered: true } : entry
  );
  if (
    agent === undefined ||
    server.harnesses.some((entry) => entry.id === agent.id)
  ) {
    return;
  }
  server.harnesses = [
    ...server.harnesses,
    {
      available: true,
      binaryPath: "/managed/bin/qwen-code",
      binaryPathOverride: null,
      command: "qwen-code",
      configOptions: [],
      id: agent.id,
      label: agent.name,
      promptSteers: false,
      signInRequired: false,
      source: "registry",
      verified: agent.verified,
    },
  ];
};

/** Registers a custom ACP command as a new provider card. */
const registerCustomProvider = (
  server: FakeServer,
  registration: RegisterHarnessInput
): void => {
  const id = registration.id ?? "";
  const customCommand = [
    registration.command ?? "",
    ...(registration.args ?? []),
  ].join(" ");
  server.harnesses = [
    ...server.harnesses,
    {
      available: true,
      binaryPath: null,
      binaryPathOverride: null,
      command: customCommand,
      configOptions: [],
      id,
      label: registration.label ?? id,
      promptSteers: false,
      signInRequired: false,
      source: "custom",
    },
  ];
};

/** Registry routes (`GET /harnesses/registry`, `POST /harnesses`). */
const handleRegistryRoutes = (
  server: FakeServer,
  url: string,
  method: string,
  body: unknown
): Response | null => {
  const pathname = new URL(url).pathname;
  if (pathname.endsWith("/harnesses/registry") && method === "GET") {
    const query = new URL(url).searchParams.get("q")?.toLowerCase() ?? "";
    const agents = server.registryAgents.filter(
      (agent) => query.length === 0 || agent.name.toLowerCase().includes(query)
    );
    return json({ agents });
  }
  if (!url.endsWith("/harnesses") || method !== "POST") {
    return null;
  }
  const registration = body as RegisterHarnessInput;
  if (registration.source === "registry") {
    registerRegistryAgent(server, registration.registryAgentId ?? "");
  } else {
    registerCustomProvider(server, registration);
  }
  return json({ harnesses: server.harnesses });
};

/** Provider lifecycle routes (remove/install/uninstall/verify). */
const handleLifecycleRoutes = (
  server: FakeServer,
  url: string,
  method: string
): Response | null => {
  const removeMatch = /\/harnesses\/(?<harnessId>[^/]+)$/u.exec(url);
  const removeId = removeMatch?.groups?.harnessId;
  if (removeId !== undefined && method === "DELETE") {
    const harnessId = decodeURIComponent(removeId);
    server.harnesses = server.harnesses.filter(
      (entry) => entry.id !== harnessId
    );
    return json({ harnesses: server.harnesses });
  }
  const installMatch = /\/harnesses\/(?<harnessId>[^/]+)\/install$/u.exec(url);
  const installId = installMatch?.groups?.harnessId;
  if (installId !== undefined && method === "POST") {
    const harnessId = decodeURIComponent(installId);
    server.harnesses = server.harnesses.map((entry) =>
      entry.id === harnessId
        ? {
            ...entry,
            activeSource: "managed",
            available: true,
            binaryPath: "/data/managed/gemini",
            installState: "installed",
            managedBinaryPath: "/data/managed/gemini",
            managedVersion: "0.9.2",
          }
        : entry
    );
    return json({ harnesses: server.harnesses });
  }
  if (installId !== undefined && method === "DELETE") {
    const harnessId = decodeURIComponent(installId);
    server.harnesses = server.harnesses.map((entry) =>
      entry.id === harnessId
        ? {
            ...entry,
            activeSource: null,
            available: false,
            binaryPath: null,
            installState: "not_installed",
            managedBinaryPath: null,
            managedVersion: null,
          }
        : entry
    );
    return json({ harnesses: server.harnesses });
  }
  const verifyMatch = /\/harnesses\/(?<harnessId>[^/]+)\/verify$/u.exec(url);
  const verifyId = verifyMatch?.groups?.harnessId;
  if (verifyId !== undefined && method === "POST") {
    const result: HarnessVerifyResultDto = {
      activeSource: "path",
      binaryPath: "/usr/local/bin/gemini",
      detectedVersion: "0.9.1",
      harnessId: decodeURIComponent(verifyId),
      ok: true,
      skippedCandidates: [],
    };
    return json(result);
  }
  return null;
};

const installFakeServer = (): FakeServer => {
  const server: FakeServer = {
    activeProfileId: "balanced",
    bodies: [],
    calls: [],
    harnesses: makeHarnesses(),
    profiles: seedProfiles(),
    registryAgents: makeRegistryAgents(),
    urls: [],
  };

  globalThis.fetch = vi.fn(
    async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      server.calls.push(`${method} ${new URL(url).pathname}`);
      server.urls.push(url);
      const body =
        typeof init?.body === "string"
          ? (JSON.parse(init.body) as unknown)
          : null;
      server.bodies.push(body);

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
      const providerResponse =
        handleRegistryRoutes(server, url, method, body) ??
        handleLifecycleRoutes(server, url, method);
      if (providerResponse !== null) {
        return providerResponse;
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

  it("shows provider status, saves binary overrides, and refreshes models", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Providers");

    const vibeCard = screen.getByTestId("provider-card-vibe-acp");
    expect(within(vibeCard).getByText("Mistral Vibe")).toBeTruthy();
    expect(within(vibeCard).getByText("Available (PATH)")).toBeTruthy();
    expect(
      within(screen.getByTestId("provider-card-antigravity")).getByText(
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
        within(screen.getByTestId("provider-card-antigravity")).getByText(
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

  it("installs an installable provider and flips the card to Managed", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Providers");

    const geminiCard = screen.getByTestId("provider-card-gemini");
    expect(within(geminiCard).getByText("Not installed")).toBeTruthy();
    expect(within(geminiCard).queryByText("Uninstall")).toBeNull();

    await fireEvent.click(
      within(geminiCard).getByRole("button", { name: "Install Gemini CLI" })
    );
    await waitFor(() => {
      expect(server.calls).toContain("POST /harnesses/gemini/install");
    });
    await waitFor(() => {
      expect(
        within(screen.getByTestId("provider-card-gemini")).getByText(
          "Available (Managed)"
        )
      ).toBeTruthy();
    });
    expect(
      within(screen.getByTestId("provider-card-gemini")).getByRole("button", {
        name: "Uninstall Gemini CLI",
      })
    ).toBeTruthy();
  });

  it("renders skipped and blocked PATH candidate diagnostics on the card", async () => {
    await renderPage();
    await openTab("Providers");

    const geminiCard = screen.getByTestId("provider-card-gemini");
    expect(
      within(geminiCard).getByTestId("provider-diagnostics-gemini")
    ).toBeTruthy();
    expect(within(geminiCard).getByText(/usr\/bin\/gemini/u)).toBeTruthy();
    expect(
      within(geminiCard).getByText(/version 0\.1 is below the required 0\.3/u)
    ).toBeTruthy();
    expect(
      within(geminiCard).getByTestId("provider-candidate-blocked-gemini")
    ).toBeTruthy();
    expect(within(geminiCard).getByText(/not executable/u)).toBeTruthy();
  });

  it("verifies a provider connection and renders the feedback", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Providers");

    await fireEvent.click(
      screen.getByRole("button", { name: "Verify Gemini CLI connection" })
    );
    await waitFor(() => {
      expect(server.calls).toContain("POST /harnesses/gemini/verify");
    });
    await waitFor(() => {
      expect(
        screen.getByTestId("provider-verify-gemini").textContent
      ).toContain("Verified");
    });
    expect(screen.getByTestId("provider-verify-gemini").textContent).toContain(
      "/usr/local/bin/gemini"
    );
  });

  it("searches the registry, registers an agent, and registers a custom provider", async () => {
    const server = installFakeServer();
    await renderPage();
    await openTab("Providers");

    // Opening the Providers tab auto-loads the registry.
    await waitFor(() => {
      expect(server.calls).toContain("GET /harnesses/registry");
    });
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: "Register Qwen Code" })
      ).toBeTruthy();
    });
    // The auto-load disables Browse while in flight; wait it out.
    await waitFor(() => {
      expect(
        (
          screen.getByRole("button", {
            name: "Browse Registry",
          }) as HTMLButtonElement
        ).disabled
      ).toBe(false);
    });

    // Searching narrows the list server-side via ?q=.
    await fireEvent.input(screen.getByLabelText("Registry search"), {
      target: { value: "qwen" },
    });
    await fireEvent.click(
      screen.getByRole("button", { name: "Browse Registry" })
    );
    await waitFor(() => {
      expect(
        server.urls.some((url) => url.includes("/harnesses/registry?q=qwen"))
      ).toBeTruthy();
    });
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: "Register Qwen Code" })
      ).toBeTruthy();
      expect(
        screen.queryByRole("button", { name: "Register Zed Agent" })
      ).toBeNull();
    });

    // Registering a registry agent POSTs /harnesses and adds its card.
    await fireEvent.click(
      screen.getByRole("button", { name: "Register Qwen Code" })
    );
    await waitFor(() => {
      expect(server.calls).toContain("POST /harnesses");
    });
    await waitFor(() => {
      expect(screen.getByTestId("provider-card-qwen-code")).toBeTruthy();
    });
    await waitFor(() => {
      expect(
        (
          screen.getByRole("button", {
            name: "Register Qwen Code",
          }) as HTMLButtonElement
        ).disabled
      ).toBeTruthy();
    });

    // Registering a custom ACP command round-trips end-to-end.
    await fireEvent.click(
      screen.getByRole("button", { name: "Add custom ACP command" })
    );
    await fireEvent.input(screen.getByLabelText("Custom provider id"), {
      target: { value: "my-agent" },
    });
    await fireEvent.input(screen.getByLabelText("Custom provider label"), {
      target: { value: "My Agent" },
    });
    await fireEvent.input(screen.getByLabelText("Custom provider command"), {
      target: { value: "npx" },
    });
    await fireEvent.input(screen.getByLabelText("Custom provider arguments"), {
      target: { value: "-y my-agent-acp --verbose" },
    });
    await fireEvent.click(
      screen.getByRole("button", { name: "Register custom provider" })
    );
    await waitFor(() => {
      expect(screen.getByTestId("provider-card-my-agent")).toBeTruthy();
    });
    const registerBodies = server.bodies.filter(
      (requestBody) =>
        requestBody !== null &&
        (requestBody as RegisterHarnessInput).source !== undefined
    ) as RegisterHarnessInput[];
    expect(registerBodies.at(-1)).toEqual({
      args: ["-y", "my-agent-acp", "--verbose"],
      command: "npx",
      id: "my-agent",
      label: "My Agent",
      source: "custom",
    });
    expect(
      within(screen.getByTestId("provider-card-my-agent")).getByRole("button", {
        name: "Remove My Agent",
      })
    ).toBeTruthy();
  });
});
