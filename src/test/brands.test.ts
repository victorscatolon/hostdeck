import { describe, expect, it } from "vitest";
import { BRANDS } from "@/lib/brand-icons";
import { onBrand, osBrand, osName } from "@/lib/brands";

describe("system logos", () => {
  it("knows the IDs, their variants and unknown distributions", () => {
    expect([osBrand("ubuntu"), osBrand("opensuse-leap"), osBrand("windows"), osBrand("macos")]).toEqual(["ubuntu", "opensuse", "windows", "macos"]);
    expect([osBrand("mystery"), osName("mystery")]).toEqual(["linux", "mystery"]);
    expect([osBrand("openbsd"), osBrand(null), osName(null)]).toEqual([null, null, null]);
  });
  it("the glyph contrasts with the brand", () => {
    expect([onBrand(BRANDS.clickhouse.color), onBrand(BRANDS.macos.color)]).toEqual(["#14181a", "#ffffff"]);
  });
});
