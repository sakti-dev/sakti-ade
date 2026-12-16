import { effect, signal, type ScrollRef } from "nsh";

export const contextSections = ["Instructions", "History", "References"] as const;
type Section = (typeof contextSections)[number];

export function useContextNavigation(conversationId: () => string) {
  const section = signal<Section>("Instructions");
  const offsets = new Map<Section, number>();
  let scroller: ScrollRef | undefined;
  effect(() => {
    conversationId();
    section.set("Instructions");
  });
  return {
    section,
    setScroller: (ref: ScrollRef) => {
      scroller = ref;
    },
    measure: (label: Section, top: number) => offsets.set(label, top),
    jump: (label: Section) => {
      section.set(label);
      scroller?.scrollTo({
        y: label === "Instructions" ? 0 : (offsets.get(label) ?? 0),
        animated: false,
      });
    },
  };
}
