import { FiFileText } from "solid-icons/fi";
import { middleEllipsisPath } from "~/domains/chat/lib/path-utils";
import {
  TOOL_ICON_CLASS,
  type ToolDescriptor,
  type ToolIconCmp,
  type ToolPartData,
} from "../store";
import { extractHashlinePath, extractPath, getArgs, PATH_MAX_LENGTH } from "../shared";

const EditIcon: ToolIconCmp = () => <FiFileText size={14} />;

function editedPath(part: ToolPartData): string | undefined {
  const direct = extractPath(part);
  if (direct) return direct;
  const input = getArgs(part).input;
  return typeof input === "string" ? extractHashlinePath(input) : undefined;
}

export const editTool: ToolDescriptor = {
  names: ["edit", "apply_patch", "multi_replace_file_content", "replace_file_content"],
  icon: EditIcon,
  summary: (p) => {
    const path = editedPath(p);
    return path ? `Edited ${middleEllipsisPath(path, PATH_MAX_LENGTH)}` : "Edited file";
  },
};
