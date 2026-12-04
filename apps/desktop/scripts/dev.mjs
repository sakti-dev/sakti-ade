import { spawn } from "node:child_process";

const args = [
  "dev",
  ...(process.env["WAYLAND_DISPLAY"] ? ["--", "--ozone-platform=wayland"] : []),
  ...process.argv.slice(2),
];

const child = spawn("electron-vite", args, {
  stdio: "inherit",
  shell: process.platform === "win32",
});

child.on("exit", (code) => {
  process.exit(code ?? 0);
});
