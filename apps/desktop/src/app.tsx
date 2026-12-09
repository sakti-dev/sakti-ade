import { createRouter, defineRoutes, hashHistory } from "@solidjs/router";
import { FiSidebar } from "solid-icons/fi";
import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import type { ParentProps } from "solid-js";

import { TopRightQueues } from "./domains/chat/components/top-right-queues";
import { ChatProvider } from "./domains/chat/stores/chat-context";
import {
  replyPermission,
  resumeInterruptedWorkspaces,
  switchWorkspace,
} from "./domains/chat/stores/chat-store";
import { initializeDesktopRuntime } from "./domains/project/lib/runtime-sync";
import { createLogger } from "./shared/lib/logger";
import { createWsClient, type WsClient } from "./shared/lib/ws-client";

const appLogger = createLogger({ domain: "UI", module: "app" });
import { Inspector } from "./domains/inspector/components/inspector";
import { ProjectDock } from "./domains/project/components/project-dock";
import { SettingsButton } from "./domains/settings/components/settings-button";
import { SettingsPage } from "./domains/settings/components/settings-page";
import { TabContent } from "./domains/tabs/components/tab-content";
import { WorkspaceTabs } from "./domains/tabs/components/workspace-tabs";
import { TerminalDrawer } from "./domains/terminal/components/terminal-drawer";
import { toggleTerminalDrawer } from "./domains/terminal/stores/terminal-store";
import { ArchivedMissions } from "./domains/workspace/components/archived-missions";
import { WorkspaceSidebar } from "./domains/workspace/components/workspace-sidebar";
import { activeContextKey } from "./domains/workspace/stores/workspace-store";
import { SessionProvider } from "./shared/lib/session-context";
import { Button } from "./shared/ui/button";

const Layout = (props: ParentProps) => {
  const [leftOpen, setLeftOpen] = createSignal(true);
  const [rightOpen, setRightOpen] = createSignal(true);

  return (
    <div class="bg-background text-foreground grid h-screen grid-rows-[40px_1fr]">
      <header class="border-border bg-muted flex h-full items-center justify-between border-b select-none">
        <div class="border-border relative z-10 flex h-full w-[232px] shrink-0 items-center justify-between border-r px-3">
          <span class="text-foreground text-xs font-semibold tracking-tight">
            Sakti Code
          </span>
          <Button
            aria-expanded={leftOpen() ? "true" : "false"}
            aria-label="Toggle left sidebar"
            onClick={() => setLeftOpen((prev) => !prev)}
            size="icon"
            title="Toggle left sidebar"
            variant="ghost"
          >
            <Show fallback={<FiSidebar size={16} />} when={leftOpen()}>
              <FiSidebar size={16} />
            </Show>
          </Button>
        </div>

        <div class="flex h-full min-w-0 flex-1 items-end justify-start pr-3">
          <WorkspaceTabs />
        </div>

        <div class="border-border relative z-10 flex h-full w-[276px] shrink-0 items-center justify-end gap-1 border-l px-2">
          <SettingsButton />
          <Button
            aria-expanded={rightOpen() ? "true" : "false"}
            aria-label="Toggle right inspector"
            onClick={() => setRightOpen((prev) => !prev)}
            size="icon"
            title="Toggle right inspector"
            variant="ghost"
          >
            <Show
              fallback={
                <span class="inline-flex rotate-180">
                  <FiSidebar size={16} />
                </span>
              }
              when={rightOpen()}
            >
              <span class="inline-flex rotate-180">
                <FiSidebar size={16} />
              </span>
            </Show>
          </Button>
        </div>
      </header>

      <div class="flex min-h-0 flex-1">
        <Show when={leftOpen()}>
          <aside
            aria-label="Sidebar"
            class="border-border bg-muted flex w-[232px] shrink-0 flex-col justify-between border-r"
          >
            <div class="flex-1 overflow-y-auto p-2">
              <WorkspaceSidebar />
            </div>
            <ArchivedMissions />
            <ProjectDock />
          </aside>
        </Show>

        <main class="bg-background min-w-0 flex-1 overflow-auto">
          {props.children}
        </main>

        <Show when={rightOpen()}>
          <aside
            aria-label="Inspector"
            class="border-border bg-card flex w-[276px] shrink-0 flex-col border-l"
          >
            <Inspector />
          </aside>
        </Show>
      </div>
    </div>
  );
};

const Home = () => {
  const onKeyDown = (event: KeyboardEvent): void => {
    if (
      event.ctrlKey &&
      !event.altKey &&
      !event.shiftKey &&
      !event.metaKey &&
      (event.code === "Backquote" || event.key === "`")
    ) {
      event.preventDefault();
      void toggleTerminalDrawer(activeContextKey());
    }
  };
  window.addEventListener("keydown", onKeyDown);
  onCleanup(() => window.removeEventListener("keydown", onKeyDown));

  return (
    <div class="flex h-full flex-col">
      <div class="min-h-0 flex-1">
        <TabContent />
      </div>
      <TerminalDrawer />
    </div>
  );
};

/** The workspace shell: header + sidebars wrapping the routed tab content. */
const WorkspaceShell = () => (
  <Layout>
    <Home />
  </Layout>
);

const routes = defineRoutes([
  {
    path: "/",
    component: WorkspaceShell,
  },
  {
    path: "/settings",
    component: SettingsPage,
  },
]);

const Router = createRouter({
  routes,
  history: hashHistory(),
});

interface SaktiRuntimeGlobal {
  readonly httpUrl: string;
  readonly wsUrl: string;
  readonly token: string;
}

const getSaktiRuntime = (): SaktiRuntimeGlobal | undefined => {
  if (typeof window === "undefined") {
    return undefined;
  }
  return (window as Window & { saktiRuntime?: SaktiRuntimeGlobal })
    .saktiRuntime;
};

export const App = () => {
  const runtime = getSaktiRuntime();
  appLogger.info("sakti_runtime", {
    url: runtime ? runtime.httpUrl : "missing",
  });
  let wsClient: WsClient | undefined;
  if (runtime) {
    wsClient = createWsClient({
      baseUrl: runtime.httpUrl,
      token: runtime.token,
    });
    wsClient.connect();
    // Typed HTTP config + project sync + WS routing for script runners and
    // onboarding re-checks.
    initializeDesktopRuntime(
      { baseUrl: runtime.httpUrl, token: runtime.token },
      wsClient
    );
  }

  return (
    <SessionProvider>
      <ChatProvider
        baseUrl={runtime?.httpUrl}
        token={runtime?.token}
        wsClient={wsClient}
      >
        <Router />
        <TopRightQueues
          onOpenMission={(workspaceId) => {
            void switchWorkspace(workspaceId);
          }}
          onPermissionReply={(perm, optionId) => {
            replyPermission(perm, optionId);
          }}
          onResumeAll={async () => {
            // Server reopens every interrupted workspace in parallel
            // (session/load or session/new + SQLite handoff).
            resumeInterruptedWorkspaces();
          }}
        />
      </ChatProvider>
    </SessionProvider>
  );
};
