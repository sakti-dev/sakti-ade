import { FolderPicker } from "sakti-folder-picker";

type Choice =
  | { status: "selected"; path: string }
  | { status: "cancelled" | "busy" | "not_local" | "unavailable" };

// The only module the headless tests stub. No text-input fallback: only a
// confirmation from the native chooser can authorize a registration request.
export async function chooseProjectFolder(): Promise<Choice> {
  try {
    const choice = await FolderPicker.choose();
    if (
      choice.status === "selected" &&
      typeof choice.path === "string" &&
      choice.path.startsWith("/") &&
      !choice.path.includes("\0")
    ) {
      return { status: "selected", path: choice.path };
    }
    if (
      choice.status === "cancelled" ||
      choice.status === "not_local" ||
      choice.status === "busy"
    ) {
      return { status: choice.status };
    }
  } catch {
    // A missing GUI or dismissed native module must not grant a folder choice.
  }
  return { status: "unavailable" };
}
