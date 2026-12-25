import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";
import { useApp } from "./lib/store";

window.matchMedia ??= ((query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};
// jsdom has no layout, and virtual lists render nothing in a zero-sized box.
for (const side of ["clientWidth", "clientHeight"]) Object.defineProperty(HTMLElement.prototype, side, { configurable: true, value: 600 });
const initial = useApp.getState();
afterEach(() => {
  cleanup();
  useApp.setState(initial, true);
});
