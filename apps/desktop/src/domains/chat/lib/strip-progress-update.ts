/**
 * Matches an injected Plan progress digest at the very start of a user turn:
 * `<system_progress_update ...>...</system_progress_update>` optionally
 * followed by the `Current user message:` framing the server adds.
 */
const LEADING_PROGRESS_UPDATE =
  /^\s*<system_progress_update[\s\S]*?<\/system_progress_update>\s*(?:Current user message:\s*)?/u;

/**
 * Defensive render guard for user turn text. The server only injects
 * `<system_progress_update>` blocks into outbound ACP prompts and never into
 * SQLite `turns.user_text`, so this normally returns its input untouched; it
 * keeps any digest that leaks into stored history out of the chat UI.
 */
export const stripSystemProgressUpdate = (text: string): string => {
  let result = text;
  for (
    let match = LEADING_PROGRESS_UPDATE.exec(result);
    match !== null;
    match = LEADING_PROGRESS_UPDATE.exec(result)
  ) {
    result = result.slice(match[0].length);
  }
  return result;
};
