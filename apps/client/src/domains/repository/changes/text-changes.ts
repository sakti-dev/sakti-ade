import type { ProjectChanges } from "../mission-git/changes";

function patchLines(text: string | undefined, mark: "+" | "-") {
  if (!text) return { count: 0, lines: "" };
  const lines = text.split("\n");
  const endsInNewline = lines.at(-1) === "";
  if (endsInNewline) lines.pop();
  return {
    count: lines.length,
    lines:
      lines.map((line) => mark + line + "\n").join("") +
      (endsInNewline ? "" : "\\ No newline at end of file\n"),
  };
}

export function textChanges(
  name: string,
  changes: readonly { path: string; before?: string; after?: string }[],
): ProjectChanges[] {
  const files: ProjectChanges["files"] = [];
  for (const { path, before, after } of changes) {
    if (before === after) continue;
    const removed = patchLines(before, "-");
    const added = patchLines(after, "+");
    // These are document display names. Keep them out of the patch's line structure.
    const safePath = path.replace(/[\r\n\t]/g, " ");
    const patch =
      "diff --git a/" +
      safePath +
      " b/" +
      safePath +
      "\n" +
      (before === undefined ? "new file mode 100644\n" : "") +
      (after === undefined ? "deleted file mode 100644\n" : "") +
      (removed.count || added.count
        ? "--- " +
          (before === undefined ? "/dev/null" : "a/" + safePath) +
          "\n" +
          "+++ " +
          (after === undefined ? "/dev/null" : "b/" + safePath) +
          "\n" +
          "@@ -" +
          (removed.count ? 1 : 0) +
          "," +
          removed.count +
          " +" +
          (added.count ? 1 : 0) +
          "," +
          added.count +
          " @@\n" +
          removed.lines +
          added.lines
        : "");
    const mark = before === undefined ? "A" : after === undefined ? "D" : "M";
    files.push({
      id: path,
      path,
      project: name,
      mark,
      group: "Integrated",
      variants: [
        {
          id: path,
          title: name,
          status: "Saved",
          worker: false,
          content: { kind: "text", patch, truncated: false },
        },
      ],
    });
  }
  return [{ id: name, name, status: "ready", files, incomplete: false }];
}
