/**
 * jsdom polyfills required by `@ui-sdk/core` / `@ui-sdk/solid` popups, menus,
 * focus management, and animations in Vitest unit tests.
 */
if (typeof HTMLElement !== "undefined") {
  HTMLElement.prototype.showPopover = () => {};
  HTMLElement.prototype.hidePopover = () => {};
}

if (typeof Element !== "undefined") {
  Element.prototype.getAnimations = () => [];
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.checkVisibility = () => true;
  Element.prototype.getClientRects = () => [] as unknown as DOMRectList;
}

if (typeof document !== "undefined") {
  document.elementFromPoint = () => null;
  document.elementsFromPoint = () => [];
  const style = document.createElement("style");
  style.textContent = "[popover] { display: block !important }";
  document.head.append(style);
}

globalThis.ResizeObserver ??= class ResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
};
