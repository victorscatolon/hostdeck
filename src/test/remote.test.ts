import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Group } from "@/ipc/bindings/Group";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";
import type { TerminalConnection } from "@/ipc/bindings/TerminalConnection";
import { deleteGroup, deleteHost, deleteRemote, editRemote, hostMenu, newDesktopForHost, openConnection, openDesktop } from "@/lib/actions";
import { newDesktop, newGroup, newHost, newTerminalConnection } from "@/lib/defaults";
import type { PaneSpec } from "@/lib/layout";
import { paneInfo } from "@/lib/pane-info";
import { cleanConnection, cleanDesktop, connectionAddress, connectionErrors, desktopAddress, desktopErrors, mergeRdp, remoteItems } from "@/lib/remote";
import { portOptions, saveConnection } from "@/lib/remote-save";
import { restoreSession } from "@/lib/session-restore";
import { parseLayout, toJson } from "@/lib/workspace";
import { useEntities } from "@/stores/entities";
import { useFilter } from "@/stores/filter";
import { usePrefs } from "@/stores/prefs";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

type Args = Record<string, unknown>;
let calls: [string, Args][] = [];
let handlers: Record<string, (a: Args) => unknown> = {};
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

const desktop = (patch: Partial<RemoteDesktop> = {}): RemoteDesktop => ({ ...newDesktop(), id: "r", name: "office", address: "pc.example.com", username: "alex", ...patch });
const telnet = (patch: Partial<TerminalConnection> = {}): TerminalConnection => ({ ...newTerminalConnection(), id: "t", name: "switch", address: "10.0.0.2", ...patch });
const serial = (patch: Partial<TerminalConnection> = {}) => telnet({ id: "s", name: "router", kind: "serial", address: "", ...patch });
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  setActivePinia(createPinia());
  localStorage.clear();
  calls = [];
  handlers = { entity_save: ({ value }) => ({ ...(value as { id: string }), id: (value as { id: string }).id || "new" }) };
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
});
afterEach(() => clearMocks());
/** Answers the confirmation on screen, and returns what it listed. */
async function confirm(done: Promise<unknown>) {
  const [dialog] = useUi().dialogs;
  const props = dialog.props as { resolve: (ok: boolean) => void; items?: string[]; body?: string };
  useUi().close(dialog.id);
  props.resolve(true);
  await done;
  return props;
}

describe("remote access: forms", () => {
  it("asks for what each protocol needs", () => {
    expect(Object.values(desktopErrors(desktop()))).not.toContain(true);
    expect(desktopErrors(desktop({ username: " " })).username).toBe(true);
    expect(desktopErrors(desktop({ protocol: "vnc", username: "" })).username).toBe(false);
    expect(desktopErrors(desktop({ port: 0 })).port).toBe(true);
    expect(desktopErrors(desktop({ address: "" })).address).toBe(true);
    // Behind a host, the host itself is the default.
    expect(desktopErrors(desktop({ address: "", hostId: "h" })).address).toBe(false);
    expect(connectionErrors(telnet({ address: "a b" })).address).toBe(true);
    expect(Object.values(connectionErrors(serial({ port: 0 })))).not.toContain(true);
    for (const baudRate of [0, NaN, 9600.5, 2 ** 32]) expect(connectionErrors(serial({ baudRate })).baudRate, String(baudRate)).toBe(true);
  });
  it("does not keep what the protocol does not have", () => {
    expect(cleanDesktop(desktop({ protocol: "vnc", domain: "D", audio: true, name: " a ", address: "", hostId: "h" }))).toMatchObject({ domain: "", audio: false, name: "a", address: "127.0.0.1" });
    expect(cleanDesktop(desktop({ domain: " D ", audio: true }))).toMatchObject({ domain: "D", audio: true });
    expect(cleanConnection(serial({ hostId: "h", address: "x", baudRate: 9600 }))).toMatchObject({ hostId: null, address: "", baudRate: 9600 });
    expect(cleanConnection(telnet({ hostId: "h", baudRate: 9600, parity: "odd" }))).toMatchObject({ hostId: "h", address: "10.0.0.2", baudRate: 115_200, parity: "none" });
  });
  it("shows the address with the port that will be used", () => {
    expect(desktopAddress(desktop({ port: 0, protocol: "vnc" }))).toBe("pc.example.com:5900");
    expect(desktopAddress(desktop({ address: "fd00::1" }))).toBe("[fd00::1]:3389");
    expect(connectionAddress(telnet())).toBe("10.0.0.2:23");
    expect(connectionAddress(serial({ baudRate: 9600, dataBits: 7, parity: "even", stopBits: 2 }))).toBe("9600 7E2");
  });
  it("a .rdp file fills the connection and leaves how it is organised", () => {
    const form = desktop({ name: "", groupId: "g", hostId: "h", environment: "production", passwordSecretId: "p" });
    const merged = mergeRdp(form, { ...newDesktop(), address: "srv", port: 0, username: "", domain: "EX", clipboard: false });
    expect(merged).toMatchObject({ id: "r", name: "srv", address: "srv", port: 3389, username: "alex", domain: "EX", clipboard: false, groupId: "g", hostId: "h", environment: "production", passwordSecretId: "p" });
    expect(mergeRdp(desktop(), { ...newDesktop(), name: "other" }).name).toBe("office");
  });
});

describe("remote access: serial port", () => {
  it("is kept apart from the entry, and a failure does not create a second one", async () => {
    handlers.serial_port_set = () => {
      throw new Error("x");
    };
    const form = serial({ id: "" });
    await expect(saveConnection(form, " COM3 ")).rejects.toThrow();
    expect(form.id).toBe("new");
    delete handlers.serial_port_set;
    await saveConnection(form, "COM3");
    expect(useEntities().lists.terminalConnection).toHaveLength(1);
    expect(sent("serial_port_set")).toEqual([{ connectionId: "new", port: "COM3" }, { connectionId: "new", port: "COM3" }]);
  });
  it("is not touched when unknown, nor for Telnet", async () => {
    await saveConnection(serial(), undefined);
    await saveConnection(telnet(), "COM3");
    expect(sent("serial_port_set")).toEqual([]);
    await saveConnection(serial(), "");
    expect(sent("serial_port_set")).toEqual([{ connectionId: "s", port: null }]);
  });
  it("lists a port that is unplugged, once", () => {
    const found = [{ name: "COM3", description: "USB" }, { name: "COM4", description: null }];
    expect(portOptions(found, "COM3").map((o) => o.value)).toEqual(["", "COM3", "COM4"]);
    expect(portOptions(found, "COM9").at(-1)).toMatchObject({ value: "COM9" });
    expect(portOptions(null, "COM9").map((o) => o.value)).toEqual(["", "COM9"]);
  });
});

describe("remote access: entries", () => {
  it("are together, by name, and behind a production host are production", () => {
    const entities = useEntities();
    entities.lists.host = [{ ...newHost(), id: "h", name: "web", environment: "production" }];
    entities.lists.remoteDesktop = [desktop({ hostId: "h", environment: "dev", tags: ["win"] })];
    entities.lists.terminalConnection = [telnet({ tags: ["net"] }), serial()];
    expect(remoteItems(entities.lists.remoteDesktop, entities.lists.terminalConnection).map((r) => r.name)).toEqual(["office", "router", "switch"]);
    expect(entities.envThrough(entities.desktopById.get("r"))).toBe("production");
    expect(entities.envThrough(undefined)).toBe("none");
    expect(entities.remotesByHost.get("h")?.map((r) => r.id)).toEqual(["r"]);
    expect(entities.allTags).toEqual(["net", "win"]);
    const filter = useFilter();
    filter.text = "web";
    expect(filter.remotes.map((r) => r.id)).toEqual(["r"]);
    filter.text = "serial";
    expect(filter.remotes.map((r) => r.id)).toEqual(["s"]);
    filter.clear();
    filter.toggleTag("net");
    expect(filter.remotes.map((r) => r.id)).toEqual(["t"]);
  });
  it("name their panes, even after being deleted", () => {
    const entities = useEntities();
    entities.lists.host = [{ ...newHost(), id: "h", name: "web", environment: "production" }];
    entities.lists.remoteDesktop = [desktop({ hostId: "h" })];
    entities.lists.terminalConnection = [serial({ baudRate: 9600 })];
    const connection = (connectionId: string): PaneSpec => ({ kind: "terminal", source: { type: "connection", connectionId } });
    expect(paneInfo({ kind: "desktop", connectionId: "r" })).toMatchObject({ title: "office", env: "production", hostId: "h", subtitle: expect.stringContaining("web") as string });
    expect(paneInfo(connection("s"))).toMatchObject({ title: "router", subtitle: "9600 8N1", env: "none", hostId: null });
    expect(paneInfo(connection("gone")).title).toBeTruthy();
    expect(paneInfo({ kind: "desktop", connectionId: "gone" })).toMatchObject({ subtitle: "", hostId: null });
  });
  it("a workspace keeps both, and drops what is not valid", () => {
    const panes: PaneSpec[] = [{ kind: "desktop", connectionId: "r" }, { kind: "terminal", source: { type: "connection", connectionId: "t" } }];
    const saved = (list: unknown[]) => ({ version: 1, active: 0, tabs: list.map((pane) => ({ root: { type: "leaf", id: "x", pane } })) });
    const parsed = parseLayout(saved(panes))!;
    expect(parsed.tabs.map((x) => x.root.type === "leaf" && x.root.pane)).toEqual(panes);
    expect(parseLayout(toJson(parsed))?.tabs).toHaveLength(2);
    expect(parseLayout(saved([{ kind: "desktop" }, { kind: "terminal", source: { type: "connection", connectionId: 3 } }]))?.tabs).toEqual([]);
  });
  it("opening the app does not connect to them by itself", async () => {
    for (const pane of [{ kind: "desktop", connectionId: "r" }, { kind: "terminal", source: { type: "connection", connectionId: "t" } }]) {
      setActivePinia(createPinia());
      handlers.session_get = () => ({ version: 1, active: 0, tabs: [{ root: { type: "leaf", id: "x", pane } }] });
      usePrefs().value = { ...usePrefs().value, restoreSession: true };
      await restoreSession();
      expect(useTabs().tabs).toHaveLength(2);
      expect(useTabs().activeId).toBe(DECK_TAB);
    }
  });
});

describe("remote access: actions", () => {
  it("deleting closes the tabs of that entry only and forgets the port", async () => {
    const entities = useEntities();
    entities.lists.terminalConnection = [serial(), telnet()];
    entities.lists.remoteDesktop = [desktop()];
    openConnection("s");
    openConnection("t");
    openDesktop("r");
    for (const item of remoteItems([desktop()], [serial()])) {
      const done = deleteRemote(item);
      await confirm(done);
    }
    await flush();
    expect(sent("serial_port_set")).toEqual([{ connectionId: "s", port: null }]);
    expect(entities.lists.remoteDesktop).toEqual([]);
    expect(useTabs().tabs.slice(1).map((x) => x.root.type === "leaf" && x.root.pane)).toEqual([{ kind: "terminal", source: { type: "connection", connectionId: "t" } }]);
  });
  it("a deleted group gives its content to the one above", async () => {
    const group: Group = { ...newGroup("remote", "up"), id: "g", name: "G" };
    const entities = useEntities();
    entities.lists.group = [group];
    entities.lists.remoteDesktop = [desktop({ groupId: "g" })];
    entities.lists.terminalConnection = [telnet({ groupId: "g" }), serial()];
    await confirm(deleteGroup(group));
    expect(entities.lists.remoteDesktop[0].groupId).toBe("up");
    expect(entities.lists.terminalConnection.map((c) => c.groupId)).toEqual([null, "up"]);
    expect(entities.lists.group).toEqual([]);
  });
  it("a host lists what goes through it, in the menu and before being deleted", async () => {
    const host = { ...newHost(), id: "h", name: "web", environment: "staging" as const };
    const entities = useEntities();
    entities.lists.host = [host];
    entities.lists.remoteDesktop = [desktop({ hostId: "h" })];
    entities.lists.terminalConnection = [telnet({ hostId: "h" }), serial()];
    expect(hostMenu(host).map((m) => m.label)).toEqual(expect.arrayContaining(["office", "switch"]));
    expect((await confirm(deleteHost(host))).items).toEqual(["office", "switch"]);
    newDesktopForHost(host);
    expect(useUi().dialogs[0].props).toMatchObject({ value: { id: "", hostId: "h", address: "127.0.0.1", environment: "staging" } });
  });
  it("a copy does not share the password", () => {
    editRemote(remoteItems([desktop({ passwordSecretId: "p" })], [])[0], true);
    expect(useUi().dialogs[0].props).toMatchObject({ value: { id: "", passwordSecretId: null, address: "pc.example.com" } });
  });
});
