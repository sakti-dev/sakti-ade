export interface HarnessLaunchSpec {
  readonly id: string;
  readonly command: string;
  readonly args: readonly string[];
  readonly env?: Record<string, string>;
}

const SCRIPT_EXTENSIONS = [".ts", ".js", ".mjs"] as const;

export const resolveHarnessLaunchSpec = (harnessIdOrPath: string): HarnessLaunchSpec => {
  const isScript = SCRIPT_EXTENSIONS.some((ext) => harnessIdOrPath.endsWith(ext));
  if (isScript) {
    return {
      args: [harnessIdOrPath],
      command: process.execPath,
      id: "script",
    };
  }

  return {
    args: [],
    command: harnessIdOrPath,
    id: harnessIdOrPath,
  };
};
