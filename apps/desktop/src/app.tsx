import { createRouter, defineRoutes, hashHistory } from "@solidjs/router";
import { createSignal, Show } from "solid-js";
import type { ParentProps } from "solid-js";

import { Inspector } from "./domains/inspector/components/inspector";
import { ProjectDock } from "./domains/project/components/project-dock";
import { activeProject } from "./domains/project/stores/project-store";
import { SettingsButton } from "./domains/settings/components/settings-button";
import { ArchivedMissions } from "./domains/workspace/components/archived-missions";
import { WorkspaceSidebar } from "./domains/workspace/components/workspace-sidebar";
import { Button } from "./shared/ui/button";
import {
  PanelLeftClose,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
} from "./shared/ui/icons";

const Layout = (props: ParentProps) => {
  const [leftOpen, setLeftOpen] = createSignal(true);
  const [rightOpen, setRightOpen] = createSignal(true);

  return (
    <div class="grid h-screen grid-rows-[40px_1fr] bg-[#141416] text-[#ececef]">
      <header class="flex h-10 items-center justify-between border-b border-[#27272c] bg-[#1b1b1e] select-none">
        <div class="flex h-full w-[232px] shrink-0 items-center justify-between border-r border-[#27272c] px-3">
          <span class="text-xs font-semibold tracking-tight text-[#ececef]">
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
            <Show
              fallback={<PanelLeftOpen class="h-4 w-4" />}
              when={leftOpen()}
            >
              <PanelLeftClose class="h-4 w-4" />
            </Show>
          </Button>
        </div>

        <div class="flex h-full flex-1 items-center px-3 text-xs text-[#a1a1aa]">
          <span class="font-medium text-[#ececef]">{activeProject().name}</span>
          <span class="ml-2 font-mono text-[11px] text-[#9ca3af]">
            {activeProject().path}
          </span>
        </div>

        <div class="relative flex h-full w-[276px] shrink-0 items-center justify-end gap-1 border-l border-[#27272c] px-2">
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
              fallback={<PanelRightOpen class="h-4 w-4" />}
              when={rightOpen()}
            >
              <PanelRightClose class="h-4 w-4" />
            </Show>
          </Button>
        </div>
      </header>

      <div class="flex min-h-0 flex-1">
        <Show when={leftOpen()}>
          <aside
            aria-label="Sidebar"
            class="flex w-[232px] shrink-0 flex-col justify-between border-r border-[#27272c] bg-[#1b1b1e]"
          >
            <div class="flex-1 overflow-y-auto p-2">
              <WorkspaceSidebar />
            </div>
            <ArchivedMissions />
            <ProjectDock />
          </aside>
        </Show>

        <main class="min-w-0 flex-1 overflow-auto bg-[#141416] p-6">
          {props.children}
        </main>

        <Show when={rightOpen()}>
          <aside
            aria-label="Inspector"
            class="flex w-[276px] shrink-0 flex-col border-l border-[#27272c] bg-[#18181b]"
          >
            <div class="border-b border-[#27272c] px-3 py-2 text-xs font-medium text-[#a1a1aa]">
              Inspector
            </div>
            <Inspector />
          </aside>
        </Show>
      </div>
    </div>
  );
};

const Home = () => (
  <div class="space-y-2">
    <h1 class="text-lg font-semibold tracking-tight text-[#ececef]">
      Sakti Code
    </h1>
    <p class="text-sm text-[#a1a1aa]">
      Active project: <span class="text-[#ececef]">{activeProject().name}</span>
    </p>
  </div>
);

const routes = defineRoutes([
  {
    path: "/",
    component: Home,
  },
]);

const Router = createRouter({
  routes,
  history: hashHistory(),
});

export const App = () => (
  <Layout>
    <Router />
  </Layout>
);
