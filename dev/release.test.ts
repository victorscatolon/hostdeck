// @vitest-environment node
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { notesOf, plainNotes, prepare } from "./release.ts";

/** Key and signatures in minisign's format, as `tauri signer` writes them. */
function signer() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const id = Buffer.from("12345678");
  const file = (kind: string, body: Buffer) =>
    Buffer.from(`untrusted comment: test\n${Buffer.concat([Buffer.from(kind), id, body]).toString("base64")}\n`).toString("base64");
  return {
    key: file("Ed", publicKey.export({ format: "der", type: "spki" }).subarray(-32)),
    sign: (data: string) => file("ED", sign(null, createHash("blake2b512").update(data).digest(), privateKey)),
  };
}

const BUILT = [
  "installers-Windows/nsis/Portopus_1.2.0_x64-setup.exe",
  "installers-macOS/dmg/Portopus_1.2.0_universal.dmg",
  "installers-macOS/macos/Portopus.app.tar.gz",
  "installers-Linux/appimage/Portopus_1.2.0_amd64.AppImage",
  "installers-Linux/deb/Portopus_1.2.0_amd64.deb",
  "installers-Linux/rpm/Portopus-1.2.0-1.x86_64.rpm",
  "installers-Android/Portopus_1.2.0_arm64.apk",
];
let dir = "";
const { key, sign: signature } = signer();
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "portopus-release-"));
  for (const path of BUILT) {
    const file = join(dir, "in", path);
    mkdirSync(join(file, ".."), { recursive: true });
    writeFileSync(file, path);
    if (!/\.(dmg|apk)$/.test(path)) writeFileSync(`${file}.sig`, signature(path));
  }
});
afterEach(() => rmSync(dir, { recursive: true }));
const run = (version = "1.2.0", pubkey = key) => prepare(join(dir, "in"), join(dir, "out"), { version, notes: "### Fixed\n\n- **Files:** x", key: pubkey });

describe("release files", () => {
  it("every updater target points to a published file, and links have fixed names", () => {
    run();
    const out = readdirSync(join(dir, "out"));
    const latest = JSON.parse(readFileSync(join(dir, "out/latest.json"), "utf8")) as { version: string; notes: string; platforms: Record<string, { url: string; signature: string }> };
    expect(latest.version).toBe("1.2.0");
    expect(Object.keys(latest.platforms)).toEqual(expect.arrayContaining(["windows-x86_64", "darwin-aarch64", "darwin-x86_64", "linux-x86_64", "linux-x86_64-deb", "linux-x86_64-rpm"]));
    for (const { url } of Object.values(latest.platforms)) {
      expect(url).toContain("/releases/download/v1.2.0/");
      expect(out).toContain(url.split("/").at(-1));
    }
    expect(out).toEqual(expect.arrayContaining(["Portopus-windows-x64-setup.exe", "Portopus-macos-universal.dmg", "Portopus-linux-x64.AppImage", "Portopus-android-arm64.apk"]));
  });
  it("refuses a missing file, another version and a signature from another key", () => {
    expect(() => run("1.3.0")).toThrow("is not version 1.3.0");
    expect(() => run("1.2.0", signer().key)).toThrow("does not match the public key");
    writeFileSync(join(dir, "in", BUILT[0]), "changed");
    expect(() => run()).toThrow("does not match the public key");
    rmSync(join(dir, "in", BUILT[0]));
    expect(() => run()).toThrow("found 0");
  });
});

describe("release notes", () => {
  const changelog = "# Changelog\n\n## [Unreleased]\n\n## [1.2.0] - 2027-01-02\n\n### Added\n\n- **Files:** a long\n  line with `code`.\n- Other.\n\n## [1.1.0]\n\n- Old.\n\n[1.2.0]: https://x\n";
  it("takes only the section of the version", () => {
    expect(notesOf(changelog, "1.2.0")).toBe("### Added\n\n- **Files:** a long\n  line with `code`.\n- Other.");
    expect(notesOf(changelog, "1.1.0")).toBe("- Old.");
    expect(notesOf(changelog, "9.9.9")).toBe("");
  });
  it("becomes text for the app", () => {
    expect(plainNotes(notesOf(changelog, "1.2.0"))).toBe("Added\n\n- Files: a long line with code.\n- Other.");
  });
});
