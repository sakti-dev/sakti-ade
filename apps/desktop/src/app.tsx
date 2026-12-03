import { createRouter, defineRoutes, hashHistory } from "@solidjs/router";
import type { ParentProps } from "solid-js";

const Layout = (props: ParentProps) => (
  <div class="flex h-full flex-col bg-[#141416] text-[#e4e4e7]">
    <header class="flex h-10 items-center border-b border-[#27272c] px-4 text-xs font-medium text-[#a1a1aa]">
      Sakti Code
    </header>
    <main class="flex-1 overflow-auto p-6">{props.children}</main>
  </div>
);

const Home = () => (
  <div class="space-y-2">
    <h1 class="text-lg font-semibold tracking-tight text-white">Sakti Code</h1>
    <p class="text-sm text-[#a1a1aa]">
      Electron + SolidJS v2 + TailwindCSS v4 + Solid Router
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
