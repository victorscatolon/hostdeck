import { describe, expect, it } from "vitest";
import { folderName, joinPath } from "@/dialogs/notes/counts";

describe("folder of the exported notes", () => {
  it("suggests a name valid on every system", () => {
    expect(folderName("Runbooks: prod/2024?")).toBe("Runbooks_ prod_2024_");
    expect(folderName(" ..Anotações. ")).toBe("Anotações");
    expect(folderName("a\u0000b")).toBe("a_b");
  });
  it("follows the separator of the chosen folder", () => {
    expect(joinPath("C:\\Users\\ana\\", "Notas")).toBe("C:\\Users\\ana\\Notas");
    expect(joinPath("D:\\", "Notas")).toBe("D:\\Notas");
    expect(joinPath("\\\\server\\share", "Notas")).toBe("\\\\server\\share\\Notas");
    expect(joinPath("/home/ana", "Notas")).toBe("/home/ana/Notas");
    expect(joinPath("/", "Notas")).toBe("/Notas");
  });
});
