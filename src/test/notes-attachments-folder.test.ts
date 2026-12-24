import { describe, expect, it } from "vitest";
import { attachmentsPath } from "@/lib/notes/attachments-folder";

describe("attachments folder", () => {
  it.each([
    ["", "a/b/note", ""],
    ["/", "a/b/note", ""],
    ["Files/img", "a/b/note", "Files/img"],
    ["./", "a/b/note", "a/b"],
    [".", "a/b/note", "a/b"],
    ["./img", "a/b/note", "a/b/img"],
    ["./img", "note", "img"],
    ["./img", null, "img"],
  ])("%j from %j is %j", (setting, note, path) => expect(attachmentsPath(setting, note)).toBe(path));
});
