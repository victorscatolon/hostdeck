import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { followBack, onBack } from "@/lib/back";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

const hide = vi.hoisted(() => vi.fn());
vi.mock("@/lib/platform", async (original) => ({ ...(await original<object>()), isAndroid: true }));
vi.mock("@/ipc/commands", async (original) => ({ ...(await original<object>()), deviceHide: hide }));

/** What the activity sends. Returns whether the page took care of it. */
const press = () => !window.dispatchEvent(new Event("device-back", { cancelable: true }));

describe("the back button of a phone", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    hide.mockClear();
  });

  it("is answered only while the page follows it", () => {
    const stop = followBack();
    expect(press()).toBe(true);
    expect(hide).toHaveBeenCalledOnce();
    stop();
    expect(press()).toBe(false);
    expect(hide).toHaveBeenCalledOnce();
  });

  it("closes what is open, one thing at a time, before it leaves the app", () => {
    vi.spyOn(useVault(), "ready", "get").mockReturnValue(true);
    const ui = useUi();
    ui.drawer = true;
    let full = true;
    const drop = onBack(() => full && !(full = false));
    const stop = followBack();
    press();
    expect([ui.drawer, full]).toEqual([false, true]);
    press();
    expect(full).toBe(false);
    expect(hide).not.toHaveBeenCalled();
    press();
    expect(hide).toHaveBeenCalledOnce();
    stop();
    drop();
  });
});
