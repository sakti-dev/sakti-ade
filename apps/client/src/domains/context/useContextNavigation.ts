import { computed, signal, type ScrollRef } from "nsh";

export const contextSections = ["Instructions", "History", "References"] as const;
type Section = (typeof contextSections)[number];

export function useContextNavigation(conversationId: () => string) {
  const scope = computed(() => ({ conversation: conversationId() }));
  const selection = signal<{ scope: ReturnType<typeof scope>; section: Section }>();
  const section = () => {
    const current = selection();
    return current && current.scope === scope() ? current.section : "Instructions";
  };
  const offsets = new Map<Section, number>();
  let scroller: ScrollRef | undefined;
  return {
    section,
    setScroller: (ref: ScrollRef) => {
      scroller = ref;
    },
    measure: (label: Section, top: number) => offsets.set(label, top),
    jump: (label: Section) => {
      selection.set({ scope: scope(), section: label });
      scroller?.scrollTo({
        y: label === "Instructions" ? 0 : (offsets.get(label) ?? 0),
        animated: false,
      });
    },
  };
}
