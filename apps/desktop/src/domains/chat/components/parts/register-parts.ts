import { NoticePart } from "./notice-part";
import { OmMarkerPart } from "./om-marker-part";
import { registerPartComponent } from "./part-registry";
import { TextPart } from "./text-part";
import { ToolPart } from "./tool-part";

let registered = false;

export function registerDefaultPartComponents(): void {
  if (registered) {
    return;
  }

  registerPartComponent("text", TextPart);
  registerPartComponent("tool_call", ToolPart);
  registerPartComponent("notice", NoticePart);
  registerPartComponent("om_marker", OmMarkerPart);

  registered = true;
}

export function resetRegistration(): void {
  registered = false;
}
