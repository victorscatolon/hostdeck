import { mount } from "@vue/test-utils";
import { defineComponent, h, nextTick, ref, withDirectives } from "vue";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import TooltipHost from "@/components/TooltipHost.vue";
import { placeTip, vTip } from "@/lib/tooltip";

describe("place", () => {
  const view = { width: 800, height: 600 };
  const tip = { width: 100, height: 30 };
  it("goes to the side asked, centred, with the arrow on the element", () => {
    expect(placeTip({ left: 4, top: 100, width: 32, height: 32 }, tip, view, "right")).toEqual({ side: "right", left: 44, top: 101, arrow: 15 });
  });
  it("changes side without room and stays inside the window", () => {
    expect(placeTip({ left: 760, top: 570, width: 30, height: 26 }, tip, view, "bottom")).toEqual({ side: "top", left: 694, top: 532, arrow: 81 });
  });
});

describe("tooltip", () => {
  const text = ref("Hosts");
  const Page = defineComponent(() => () => [withDirectives(h("button", { "aria-label": "Hosts" }), [[vTip, { text: text.value, combo: "Ctrl+B" }]]), h("p"), h(TooltipHost)]);
  let page: ReturnType<typeof mount>;
  const over = (selector: string) => document.querySelector(selector)!.dispatchEvent(new PointerEvent("pointerover", { bubbles: true }));
  const shown = () => document.querySelector("[role=tooltip]")?.textContent ?? null;
  beforeEach(() => {
    vi.useFakeTimers();
    text.value = "Hosts";
    page = mount(Page, { attachTo: document.body });
  });
  afterEach(() => {
    page.unmount();
    vi.useRealTimers();
  });
  it("appears after a moment, follows the text and leaves with the pointer", async () => {
    over("button");
    await nextTick();
    expect(shown()).toBeNull();
    await vi.advanceTimersByTimeAsync(400);
    expect(shown()).toBe("HostsCtrl+B");
    expect(document.querySelector("button")!.getAttribute("aria-describedby")).toBe("app-tooltip");
    text.value = "Servers";
    await nextTick();
    await nextTick();
    expect(shown()).toBe("ServersCtrl+B");
    over("p");
    await nextTick();
    expect(shown()).toBeNull();
    expect(document.querySelector("button")!.hasAttribute("aria-describedby")).toBe(false);
  });
  it("a click cancels it", async () => {
    over("button");
    document.querySelector("button")!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    await vi.advanceTimersByTimeAsync(400);
    expect(shown()).toBeNull();
  });
});
