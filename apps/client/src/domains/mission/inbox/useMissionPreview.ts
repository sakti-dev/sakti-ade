import { cleanup, signal, windowSize, type Point, type ViewRef } from "nsh";
import type { InboxMission } from "./inbox-model";

const windowInset = 8;
const rowGap = 18;
const openDelayMs = 100;
const closeDelayMs = 150;

export function useMissionPreview() {
  let pendingRow: ViewRef | undefined;
  let generation = 0;
  let openTimer: ReturnType<typeof setTimeout> | undefined;
  let closeTimer: ReturnType<typeof setTimeout> | undefined;
  const active = signal<{ row: ViewRef; mission: () => InboxMission; point: Point } | null>(null);
  const height = signal(0);
  const width = () => Math.max(0, Math.min(320, windowSize().width - 2 * windowInset));

  const cancelClose = () => clearTimeout(closeTimer);
  function cancelOpen() {
    clearTimeout(openTimer);
    pendingRow = undefined;
    generation++;
  }
  function close() {
    cancelClose();
    cancelOpen();
    if (active()) active.set(null);
  }
  function show(row: ViewRef, mission: () => InboxMission, fromKeyboard: boolean) {
    cancelClose();
    if (active()?.row === row) {
      cancelOpen();
      return;
    }
    cancelOpen();
    pendingRow = row;
    const request = ++generation;
    async function open() {
      const measured = await row.measure();
      if (request !== generation) return;
      pendingRow = undefined;
      if (!measured) {
        close();
        return;
      }
      active.set({
        row,
        mission,
        point: {
          x: measured.pagePosition.x + measured.bounds.size.width + rowGap,
          y: measured.pagePosition.y,
        },
      });
    }
    if (fromKeyboard || active()) void open();
    else openTimer = setTimeout(() => void open(), openDelayMs);
  }
  function scheduleClose(row: ViewRef) {
    if (pendingRow === row) cancelOpen();
    if (active()?.row !== row) return;
    cancelClose();
    closeTimer = setTimeout(() => {
      if (active()?.row === row) active.set(null);
    }, closeDelayMs);
  }
  function removeRow(row: ViewRef) {
    if (pendingRow === row) cancelOpen();
    if (active()?.row === row) active.set(null);
  }
  function position(point: Point) {
    return {
      width: width(),
      left: Math.max(windowInset, Math.min(point.x, windowSize().width - width() - windowInset)),
      top: Math.max(windowInset, Math.min(point.y, windowSize().height - height() - windowInset)),
    };
  }
  cleanup(() => {
    cancelClose();
    cancelOpen();
  });

  return { active, position, height, close, show, scheduleClose, cancelClose, removeRow };
}
