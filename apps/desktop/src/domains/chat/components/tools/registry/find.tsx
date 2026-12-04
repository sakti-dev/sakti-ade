import { FiFilter } from "solid-icons/fi";
import { TOOL_ICON_CLASS, type ToolDescriptor, type ToolIconCmp } from "../store";
import { getArgs } from "../shared";

const FindIcon: ToolIconCmp = () => <FiFilter size={14} />;

export const findTool: ToolDescriptor = {
  names: ["find", "find_by_name"],
  group: "explore",
  icon: FindIcon,
  summary: (p) => {
    const args = getArgs(p);
    const pattern =
      (typeof args.pattern === "string" ? args.pattern : undefined) ??
      (typeof args.glob === "string" ? args.glob : undefined) ??
      "*";
    const path = typeof args.path === "string" ? args.path : undefined;
    return `Found files matching ${pattern}${path ? ` in ${path}` : ""}`;
  },
};
