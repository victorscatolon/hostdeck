import { beforeEach, describe, expect, it, vi } from "vitest";

const call = vi.hoisted(() => vi.fn<(name: string, args?: { path?: string; written?: boolean }) => Promise<void>>());
vi.mock("@tauri-apps/api/core", () => ({ invoke: call }));
import { expectFile, invoke } from "@/ipc/invoke";

const names = () => call.mock.calls.map(([name, args]) => (name === "device_deliver" ? `${name} ${args?.path} ${args?.written}` : name));
beforeEach(() => void call.mockReset().mockResolvedValue(undefined));

describe("commands that save in a place chosen on the phone", () => {
  it("hands over the file after the command that writes it, once", async () => {
    expectFile("/app/a.csv");
    await invoke("sftp_list", { path: "/app" });
    await invoke("db_export", { request: { target: { path: "/app/a.csv" } } });
    await invoke("db_export", { request: { target: { path: "/app/a.csv" } } });
    expect(names()).toEqual(["sftp_list", "db_export", "device_deliver /app/a.csv true", "db_export"]);
  });
  it("hands over a folder when something is written into it", async () => {
    expectFile("/app/folder");
    await invoke("notes_export", { path: "/app/folder/notes" });
    expect(names()).toEqual(["notes_export", "device_deliver /app/folder true"]);
  });
  it("gives up on the file of a command that failed, and tells its error", async () => {
    expectFile("/app/b.csv");
    call.mockImplementation((name) => Promise.reject(new Error(name === "db_export" ? "no table" : "no file")));
    await expect(invoke("db_export", { path: "/app/b.csv" })).rejects.toThrow("no table");
    expect(names()).toEqual(["db_export", "device_deliver /app/b.csv false"]);
  });
});
