import type { ITheme } from "@xterm/xterm";
import { t } from "@/i18n";
import { PALETTES } from "./terminal-palettes";
import { appTheme } from "@/lib/app-themes";

const dark: ITheme = {
  background: "#0f1516",
  foreground: "#dbe4e4",
  cursor: "#4dbdab",
  cursorAccent: "#0f1516",
  selectionBackground: "#2b5a54",
  black: "#1f2a2c",
  red: "#ee7f76",
  green: "#8fc77f",
  yellow: "#e2b45c",
  blue: "#7db0e4",
  magenta: "#d694bd",
  cyan: "#5fc6b6",
  white: "#c9d4d5",
  brightBlack: "#74888b",
  brightRed: "#f79d95",
  brightGreen: "#acd99d",
  brightYellow: "#f0ca82",
  brightBlue: "#a3c9f0",
  brightMagenta: "#e6b3d2",
  brightCyan: "#8adccf",
  brightWhite: "#f1f6f6",
};
const light: ITheme = {
  background: "#f5f8f8",
  foreground: "#152022",
  cursor: "#0a6e61",
  cursorAccent: "#f5f8f8",
  selectionBackground: "#bcdcd6",
  black: "#152022",
  red: "#b0261f",
  green: "#2f6b22",
  yellow: "#7a5200",
  blue: "#1d5a94",
  magenta: "#8a3b66",
  cyan: "#0a6e61",
  white: "#55666a",
  brightBlack: "#5c6c70",
  brightRed: "#c4372f",
  brightGreen: "#3b7d2c",
  brightYellow: "#8a5f00",
  brightBlue: "#2a6cad",
  brightMagenta: "#a04a7a",
  brightCyan: "#127c6e",
  brightWhite: "#2f3f42",
};
const contrast: ITheme = {
  ...dark,
  background: "#000000",
  foreground: "#ffffff",
  cursor: "#ffffff",
  cursorAccent: "#000000",
  selectionBackground: "#2f6f66",
  brightBlack: "#9fb0b3",
  white: "#e6eded",
  brightWhite: "#ffffff",
};

const ANSI = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"] as const;
const bright = (name: string) => `bright${name[0].toUpperCase()}${name.slice(1)}`;
const fromPalette = (colors: string): ITheme => {
  const [background, foreground, cursor, selectionBackground, ...ansi] = colors.split(" ").map((c) => `#${c}`);
  return { background, foreground, cursor, cursorAccent: background, selectionBackground, ...Object.fromEntries([...ANSI, ...ANSI.map(bright)].map((name, i) => [name, ansi[i]])) };
};
const THEMES = new Map<string, ITheme>([["dark", dark], ["light", light], ["contrast", contrast], ...PALETTES.map(([id, , colors]) => [id, fromPalette(colors)] as const)]);

/** "hostdeck" follows the app's theme; the others are fixed. */
export const OWN_THEMES = ["hostdeck", "dark", "light", "contrast"] as const;
export const TERMINAL_THEMES: readonly string[] = [...OWN_THEMES, ...PALETTES.map(([id]) => id)];
const NAMES = new Map(PALETTES.map(([id, name]) => [id, name]));
/** Themes with an author keep their name; the app's own ones are translated. */
export const themeName = (id: string) => NAMES.get(id) ?? t(`settings.terminalTheme.${(OWN_THEMES as readonly string[]).includes(id) ? id : "hostdeck"}`);

/** An unknown name, from another version, falls back to the app's theme. */
export const terminalTheme = (name: string, app: string): ITheme => THEMES.get(name) ?? appTheme(app)?.terminal ?? (app === "dark" ? dark : light);
