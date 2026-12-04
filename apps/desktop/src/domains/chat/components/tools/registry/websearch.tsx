import { FiGlobe } from "solid-icons/fi";
import { TOOL_ICON_CLASS, type ToolDescriptor, type ToolIconCmp } from "../store";
import { getArgs } from "../shared";

const WebsearchIcon: ToolIconCmp = () => <FiGlobe size={14} />;

export const websearchTool: ToolDescriptor = {
  names: ["websearch"],
  icon: WebsearchIcon,
  summary: (p) => {
    const query = typeof getArgs(p).query === "string" ? (getArgs(p).query as string) : "";
    return `Searched the web: "${query}"`;
  },
};
