import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import TokenTutorial from "@/components/accounts/TokenTutorial.vue";
import { i18n } from "@/i18n";
import { daysLeft, expiryState } from "@/lib/accounts/expiry";
import { announce, noticeClicked, onNoticeOpen, openWaiting } from "@/lib/notifications";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

let shown: { title: string; body: string; target: string }[] = [];
const status = (state: "locked" | "unlocked") => (useVault().status = { state, keychainAvailable: false, keychainEnabled: false });
const notice = (n: number) => ({ title: "Review requested", subject: `web !${n}`, detail: "Secret plan", item: `mr-${n}` });
const summary = (n: number) => `${n} news`;

beforeEach(() => {
  setActivePinia(createPinia());
  shown = [];
  mockIPC((cmd, args) => {
    if (cmd === "notification_show") shown.push((args as { notice: (typeof shown)[number] }).notice);
  });
  status("unlocked");
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
});
afterEach(() => {
  vi.restoreAllMocks();
  clearMocks();
});

describe("notifications", () => {
  it("leave the title of the item out unless asked for", async () => {
    await announce("git", [notice(1)], summary);
    usePrefs().value.notificationTitles = true;
    await announce("git", [notice(1)], summary);
    expect(shown.map((n) => n.body)).toEqual(["web !1", "web !1: Secret plan"]);
  });
  it("become one when there are many", async () => {
    await announce("git", [1, 2, 3].map(notice), summary);
    expect(shown).toHaveLength(3);
    await announce("git", [1, 2, 3, 4].map(notice), summary);
    expect(shown[3]).toMatchObject({ title: "4 news", body: "" });
  });
  it("stay inside the app when it is in front, and out of the system when turned off", async () => {
    usePrefs().value.systemNotifications = false;
    await announce("git", [notice(1)], summary);
    expect(useUi().toasts).toHaveLength(0);
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    await announce("git", [notice(1)], summary);
    expect(useUi().toasts).toHaveLength(1);
    expect(shown).toEqual([]);
  });
  it("say nothing with the vault locked", async () => {
    status("locked");
    await announce("git", [notice(1)], summary);
    expect(shown).toEqual([]);
  });
  it("open the item of their module, after the unlock if needed", async () => {
    const opened: unknown[] = [];
    onNoticeOpen("git", (item) => opened.push(["git", item]));
    onNoticeOpen("boards", (item) => opened.push(["boards", item]));
    await announce("boards", [notice(7)], summary);
    status("locked");
    noticeClicked(shown[0].target);
    expect(opened).toEqual([]);
    status("unlocked");
    openWaiting();
    openWaiting();
    expect(opened).toEqual([["boards", "mr-7"]]);
    expect(() => noticeClicked("not json")).not.toThrow();
  });
});

describe("expiry of a token", () => {
  const now = new Date(2026, 11, 26, 23, 30);
  it("counts days, not hours", () => {
    expect(daysLeft("2026-12-27", now)).toBe(1);
    expect(daysLeft("2027-12-26", now)).toBe(365);
  });
  it("warns 14 days before", () => {
    const states = ["2027-01-10", "2027-01-09", "2026-12-27", "2026-12-26", "never"].map((d) => expiryState(d, now));
    expect(states).toEqual(["ok", "soon", "soon", "expired", "none"]);
    expect(expiryState(null, now)).toBe("none");
  });
});

describe("tutorial of the token", () => {
  const ways = [
    { id: "a", label: "Classic", steps: ["One", "Two"], url: "https://git.example/tokens" },
    { id: "b", label: "Granular", steps: ["Three"], url: null },
  ];
  it("shows the steps of the chosen way and only opens a known page", async () => {
    const view = mount(TokenTutorial, { props: { ways, problems: [{ when: "Refused", then: "Copy it again" }] }, global: { plugins: [i18n] } });
    expect(view.findAll("li").map((x) => x.text())).toEqual(["One", "Two"]);
    expect(view.get(".btn").attributes("disabled")).toBeUndefined();
    await view.findAll("[aria-pressed]")[1].trigger("click");
    expect(view.findAll("li").map((x) => x.text())).toEqual(["Three"]);
    expect(view.get(".btn").attributes("disabled")).toBeDefined();
    expect(view.text()).toContain("Copy it again");
  });
});
