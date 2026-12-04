import { FiFileText, FiFolder } from "solid-icons/fi";
import { Show } from "solid-js";
import { middleEllipsisPath } from "~/domains/chat/lib/path-utils";
import {
  TOOL_ICON_CLASS,
  type ToolDescriptor,
  type ToolIconCmp,
  type ToolPartData,
} from "../store";
import { extractPath, PATH_MAX_LENGTH } from "../shared";

const isDir = (p: ToolPartData): boolean =>
  (p.details as { kind?: string } | undefined)?.kind === "directory";

const ReadIcon: ToolIconCmp = (props) => (
  <Show when={isDir(props.part)} fallback={<FiFileText size={14} />}>
    <FiFolder size={14} />
  </Show>
);

export const readTool: ToolDescriptor = {
  names: ["read", "file_read", "read_file", "view_file"],
  group: "explore",
  icon: ReadIcon,
  summary: (p) =>
    `${isDir(p) ? "List" : "Read"} ${middleEllipsisPath(extractPath(p) ?? "unknown", PATH_MAX_LENGTH)}`,
};
