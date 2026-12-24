import type { ITheme } from "@xterm/xterm";

export interface AppTheme {
  id: string;
  /** Proper name, the same in every language. */
  name: string;
  dark: boolean;
  /** Colours of the terminal when it follows the app. The background is the theme's `--bg`. */
  terminal: ITheme;
}

/** Themes besides "light" and "dark". Each one has its `[data-theme]` block in tokens.css. */
export const APP_THEMES: readonly AppTheme[] = [
  {
    id: "claude",
    name: "Claude",
    dark: true,
    terminal: {
      background: "#2f2f2d", foreground: "#e6e2da", cursor: "#e58e70", cursorAccent: "#2f2f2d", selectionBackground: "#66463a",
      black: "#20201e", red: "#f07f83", green: "#a9c181", yellow: "#e3b566", blue: "#8fb8dc", magenta: "#d3a5cd", cyan: "#85c2bd", white: "#d3cec4",
      brightBlack: "#9e988d", brightRed: "#f8a3a5", brightGreen: "#c2d79d", brightYellow: "#f0cb8a", brightBlue: "#b0cfea", brightMagenta: "#e4c0df", brightCyan: "#a6d7d2", brightWhite: "#faf9f5",
    },
  },
  {
    id: "github-dark",
    name: "GitHub Dark",
    dark: true,
    terminal: {
      background: "#0d1117", foreground: "#e6edf3", cursor: "#58a6ff", cursorAccent: "#0d1117", selectionBackground: "#264f78",
      black: "#484f58", red: "#ff7b72", green: "#3fb950", yellow: "#d29922", blue: "#58a6ff", magenta: "#bc8cff", cyan: "#39c5cf", white: "#b1bac4",
      brightBlack: "#6e7681", brightRed: "#ffa198", brightGreen: "#56d364", brightYellow: "#e3b341", brightBlue: "#79c0ff", brightMagenta: "#d2a8ff", brightCyan: "#56d4dd", brightWhite: "#ffffff",
    },
  },
  {
    id: "dracula",
    name: "Dracula",
    dark: true,
    terminal: {
      background: "#282a36", foreground: "#f8f8f2", cursor: "#f8f8f2", cursorAccent: "#282a36", selectionBackground: "#44475a",
      black: "#21222c", red: "#ff5555", green: "#50fa7b", yellow: "#f1fa8c", blue: "#bd93f9", magenta: "#ff79c6", cyan: "#8be9fd", white: "#f8f8f2",
      brightBlack: "#7c8bbd", brightRed: "#ff6e6e", brightGreen: "#69ff94", brightYellow: "#ffffa5", brightBlue: "#d6acff", brightMagenta: "#ff92df", brightCyan: "#a4ffff", brightWhite: "#ffffff",
    },
  },
  {
    id: "ayu-dark",
    name: "Ayu Dark",
    dark: true,
    terminal: {
      background: "#0d1017", foreground: "#cfcdc6", cursor: "#e6b450", cursorAccent: "#0d1017", selectionBackground: "#2a4a6b",
      black: "#1c2230", red: "#f07178", green: "#aad94c", yellow: "#ffb454", blue: "#59c2ff", magenta: "#d2a6ff", cyan: "#95e6cb", white: "#c7c7c7",
      brightBlack: "#737b88", brightRed: "#f6959a", brightGreen: "#c2e77a", brightYellow: "#ffcc80", brightBlue: "#85d2ff", brightMagenta: "#e0c2ff", brightCyan: "#b5f0dc", brightWhite: "#ffffff",
    },
  },
];

export const appTheme = (id: string) => APP_THEMES.find((v) => v.id === id);

/** Theme to draw. "system", or an id this version does not know, follows the system. */
export const resolveTheme = (id: string, systemDark: boolean): string =>
  id === "light" || id === "dark" || appTheme(id) ? id : systemDark ? "dark" : "light";

export const isDark = (id: string): boolean => appTheme(id)?.dark ?? id === "dark";
