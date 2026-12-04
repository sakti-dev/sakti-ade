import { FiFileText } from "solid-icons/fi";
import { middleEllipsisPath } from "~/domains/chat/lib/path-utils";
import { TOOL_ICON_CLASS, type ToolDescriptor, type ToolIconCmp } from "../store";
import { extractPath, PATH_MAX_LENGTH } from "../shared";

const WriteIcon: ToolIconCmp = () => <FiFileText size={14} />;

export const writeTool: ToolDescriptor = {
  names: ["write", "write_to_file"],
  icon: WriteIcon,
  summary: (p) => `Created ${middleEllipsisPath(extractPath(p) ?? "unknown", PATH_MAX_LENGTH)}`,
};
