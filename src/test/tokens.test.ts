import { describe, expect, it } from "vitest";
import { APP_THEMES } from "@/lib/app-themes";
import css from "@/styles/tokens.css?raw";

function theme(selector: string): Record<string, string> {
  const body = css.slice(css.indexOf(selector)).split("{")[1].split("}")[0];
  return Object.fromEntries([...body.matchAll(/--([\w-]+):\s*(#[\da-f]{6})/g)].map((m) => [m[1], m[2]]));
}
const channel = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
const luminance = (hex: string) => [1, 3, 5].map((i) => channel(parseInt(hex.slice(i, i + 2), 16) / 255)).reduce((s, c, i) => s + c * [0.2126, 0.7152, 0.0722][i], 0);
function ratio(a: string, b: string) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const text: [string, string[]][] = [
  ["text", ["bg", "panel", "raised", "hover", "accent-soft", "danger-soft", "prod-soft"]],
  ["muted", ["bg", "panel", "raised", "hover", "accent-soft", "danger-soft"]],
  ["faint", ["bg", "panel", "raised", "hover"]],
  ["accent", ["bg", "panel", "raised"]],
  ["danger", ["bg", "panel", "raised", "danger-soft"]],
  ["prod", ["bg", "panel", "raised", "prod-soft"]],
  ["on-accent", ["accent", "accent-hover"]],
  ["on-danger", ["danger", "danger-hover"]],
  ["prod-ink", ["prod-mark"]],
  ...["keyword", "string", "number", "comment", "type"].map((s): [string, string[]] => [`syn-${s}`, ["bg", "raised"]]),
];
const shapes: [string, string[]][] = [
  ["edge", ["bg", "panel", "raised"]],
  ...["slate", "blue", "cyan", "green", "olive", "pink", "indigo"].map((c): [string, string[]] => [`tag-${c}`, ["bg", "panel", "raised"]]),
];

describe.each(["light", "dark", ...APP_THEMES.map((v) => v.id)])("AA contrast in the %s theme", (id) => {
  const c = theme(`[data-theme="${id}"]`);
  it("defines every colour", () => expect(Object.keys(c)).toEqual(Object.keys(theme('[data-theme="dark"]'))));
  it.each(text.flatMap(([fg, bgs]) => bgs.map((bg) => [fg, bg] as const)))("text %s over %s ≥ 4.5", (fg, bg) => {
    expect(ratio(c[fg], c[bg])).toBeGreaterThanOrEqual(4.5);
  });
  it.each(shapes.flatMap(([fg, bgs]) => bgs.map((bg) => [fg, bg] as const)))("outline %s over %s ≥ 3", (fg, bg) => {
    expect(ratio(c[fg], c[bg])).toBeGreaterThanOrEqual(3);
  });
});

it.each(APP_THEMES)("the terminal of $name has the app's background", ({ id, terminal }) => {
  expect(terminal.background).toBe(theme(`[data-theme="${id}"]`).bg);
});
