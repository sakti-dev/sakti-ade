import type { Turn } from "~/domains/chat/types";

const BASE_TURN_HEIGHT = 80;
const CHARS_PER_LINE = 80;
const LINE_HEIGHT = 22;

export const clearPretextCache = (): void => {
  // No-op without pretext cache
};

export const estimateTurnHeight = (turn: Turn, containerWidth: number): number => {
  const widthChars = containerWidth > 0 ? Math.max(40, Math.floor(containerWidth / 8)) : CHARS_PER_LINE;
  let height = BASE_TURN_HEIGHT;

  if (turn.userMessage?.content) {
    const lines = Math.max(1, Math.ceil(turn.userMessage.content.length / widthChars));
    height += lines * LINE_HEIGHT + 24;
  }

  if (turn.summary?.content) {
    const lines = Math.max(1, Math.ceil(turn.summary.content.length / widthChars));
    height += lines * LINE_HEIGHT + 24;
  }

  return height;
};
