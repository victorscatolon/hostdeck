/** Common base of the editors: theme from the CSS tokens, shortcuts and languages on demand. */
import { closeBrackets, closeBracketsKeymap, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, foldGutter, foldKeymap, HighlightStyle, indentOnInput, StreamLanguage, syntaxHighlighting, type StreamParser } from "@codemirror/language";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import { EditorState, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, highlightActiveLineGutter, highlightSpecialChars, keymap, lineNumbers } from "@codemirror/view";
import { tags as h } from "@lezer/highlight";
import { t } from "@/i18n";

export const theme = EditorView.theme({
  "&": { height: "100%", backgroundColor: "var(--bg)", color: "var(--text)", fontSize: "13px" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: "var(--font-mono)", lineHeight: "1.55" },
  ".cm-content": { caretColor: "var(--accent)" },
  ".cm-cursor": { borderLeftColor: "var(--accent)", borderLeftWidth: "2px" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground": { background: "var(--accent-soft)" },
  ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--faint)", border: "none" },
  ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "color-mix(in srgb, var(--hover) 45%, transparent)" },
  ".cm-selectionMatch": { backgroundColor: "color-mix(in srgb, var(--accent) 22%, transparent)" },
  "&.cm-focused .cm-matchingBracket": { backgroundColor: "var(--accent-soft)", outline: "1px solid var(--accent)" },
  ".cm-foldGutter span": { color: "var(--faint)" },
  ".cm-panels": { backgroundColor: "var(--panel)", color: "var(--text)", borderColor: "var(--line)", fontFamily: "var(--font-sans)" },
  ".cm-panel.cm-search": { padding: "6px 30px 6px 10px" },
  ".cm-panel.cm-search label": { fontSize: "12px" },
  ".cm-textfield": { border: "1px solid var(--edge)", borderRadius: "4px", backgroundColor: "var(--raised)", color: "var(--text)", fontSize: "12px" },
  ".cm-button": { backgroundImage: "none", border: "1px solid var(--edge)", borderRadius: "4px", backgroundColor: "var(--raised)", color: "var(--text)", fontSize: "12px" },
  ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--accent) 30%, transparent)" },
  ".cm-searchMatch-selected": { outline: "1px solid var(--accent)" },
  ".cm-tooltip": { border: "1px solid var(--line)", borderRadius: "6px", backgroundColor: "var(--raised)", boxShadow: "var(--shadow)" },
  ".cm-tooltip.cm-tooltip-autocomplete > ul": { fontFamily: "var(--font-mono)", fontSize: "12px", maxHeight: "260px" },
  ".cm-tooltip-autocomplete ul li": { padding: "3px 8px" },
  ".cm-tooltip-autocomplete ul li[aria-selected]": { backgroundColor: "var(--accent-soft)", color: "var(--text)" },
  ".cm-completionDetail": { color: "var(--faint)", fontStyle: "normal" },
});
const highlight = HighlightStyle.define([
  { tag: [h.keyword, h.operatorKeyword, h.modifier, h.controlKeyword, h.definitionKeyword], color: "var(--syn-keyword)", fontWeight: "600" },
  { tag: [h.string, h.special(h.string), h.regexp, h.attributeValue], color: "var(--syn-string)" },
  { tag: [h.number, h.bool, h.null, h.atom], color: "var(--syn-number)" },
  { tag: [h.comment, h.meta], color: "var(--syn-comment)", fontStyle: "italic" },
  { tag: [h.typeName, h.className, h.standard(h.name), h.tagName, h.propertyName, h.heading], color: "var(--syn-type)" },
  { tag: h.invalid, color: "var(--danger)" },
]);

/** Colours and fonts, for editors that choose their own behaviour. */
export const editorLook: Extension = [syntaxHighlighting(highlight), theme];

/** Texts of CodeMirror's search panel, which do not go through vue-i18n. */
const PHRASES = ["Find", "Replace", "next", "previous", "all", "match case", "regexp", "by word", "replace", "replace all", "close", "Go to line", "go"] as const;
export const phrases = () => EditorState.phrases.of(Object.fromEntries(PHRASES.map((p) => [p, t(`cm.${p.replaceAll(" ", "_")}`)])));

export const baseExtensions = (): Extension[] => [
  lineNumbers(),
  foldGutter(),
  highlightSpecialChars(),
  history(),
  drawSelection({ cursorBlinkRate: 0 }),
  indentOnInput(),
  bracketMatching(),
  closeBrackets(),
  highlightActiveLine(),
  highlightActiveLineGutter(),
  highlightSelectionMatches(),
  editorLook,
  phrases(),
  keymap.of([...closeBracketsKeymap, ...defaultKeymap, ...searchKeymap, ...historyKeymap, ...foldKeymap, ...completionKeymap, indentWithTab]),
];

const stream = async (parser: Promise<StreamParser<unknown>>) => StreamLanguage.define(await parser);

/** Language by the file's extension or name; `null` leaves it as plain text. */
export async function languageFor(name: string): Promise<Extension | null> {
  const file = name.toLowerCase();
  const ext = file.includes(".") ? file.split(".").at(-1)! : file;
  if (file === "dockerfile" || file.startsWith("dockerfile.")) return stream(import("@codemirror/legacy-modes/mode/dockerfile").then((m) => m.dockerFile as StreamParser<unknown>));
  if (file.includes("nginx") || ["vhost"].includes(ext)) return stream(import("@codemirror/legacy-modes/mode/nginx").then((m) => m.nginx as StreamParser<unknown>));
  switch (ext) {
    case "sql": return (await import("@codemirror/lang-sql")).sql();
    case "json": return (await import("@codemirror/lang-json")).json();
    case "yml": case "yaml": return (await import("@codemirror/lang-yaml")).yaml();
    case "js": case "mjs": case "cjs": case "jsx": return (await import("@codemirror/lang-javascript")).javascript({ jsx: true });
    case "ts": case "tsx": return (await import("@codemirror/lang-javascript")).javascript({ typescript: true, jsx: ext === "tsx" });
    case "html": case "htm": case "vue": return (await import("@codemirror/lang-html")).html();
    case "css": return (await import("@codemirror/lang-css")).css();
    case "py": return (await import("@codemirror/lang-python")).python();
    case "php": return (await import("@codemirror/lang-php")).php();
    case "xml": case "svg": return (await import("@codemirror/lang-xml")).xml();
    case "md": return (await import("@codemirror/lang-markdown")).markdown();
    case "sh": case "bash": case "zsh": case "bashrc": case "profile": case "zshrc": case "bash_profile": return stream(import("@codemirror/legacy-modes/mode/shell").then((m) => m.shell as StreamParser<unknown>));
    case "toml": return stream(import("@codemirror/legacy-modes/mode/toml").then((m) => m.toml as StreamParser<unknown>));
    case "ini": case "conf": case "cnf": case "env": case "properties": case "service": return stream(import("@codemirror/legacy-modes/mode/properties").then((m) => m.properties as StreamParser<unknown>));
    default: return null;
  }
}
