/**
 * Low-level harness launch description. A spec is either a real binary
 * (`vibe-acp`) or a script executed by the current Node runtime
 * (`.ts`/`.js`/`.mjs` mock or custom harnesses used by tests).
 */

export interface HarnessLaunchSpec {
  readonly id: string;
  readonly command: string;
  readonly args: readonly string[];
  readonly env?: Readonly<Record<string, string>> | undefined;
}

const SCRIPT_EXTENSIONS = [".ts", ".js", ".mjs"] as const;

/** True for a harness path the current Node runtime should execute. */
export const isHarnessScriptPath = (harnessIdOrPath: string): boolean =>
  SCRIPT_EXTENSIONS.some((ext) => harnessIdOrPath.endsWith(ext));

export const resolveHarnessLaunchSpec = (
  harnessIdOrPath: string,
  options: {
    readonly args?: readonly string[] | undefined;
    readonly env?: Readonly<Record<string, string>> | undefined;
  } = {}
): HarnessLaunchSpec => {
  const extraArgs = [...(options.args ?? [])];
  const env = options.env === undefined ? {} : { env: options.env };
  if (isHarnessScriptPath(harnessIdOrPath)) {
    return {
      args: [harnessIdOrPath, ...extraArgs],
      command: process.execPath,
      id: "script",
      ...env,
    };
  }

  return {
    args: extraArgs,
    command: harnessIdOrPath,
    id: harnessIdOrPath,
    ...env,
  };
};
