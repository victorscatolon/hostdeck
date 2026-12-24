/** The editor of a Markdown note. */
import { closeBrackets, closeBracketsKeymap, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdown, commonmarkLanguage } from "@codemirror/lang-markdown";
import { foldGutter, foldKeymap, indentUnit, languageDataProp, syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, Prec, type Extension } from "@codemirror/state";
import { crosshairCursor, drawSelection, dropCursor, EditorView, highlightSpecialChars, keymap, rectangularSelection } from "@codemirror/view";
import type { NodeType } from "@lezer/common";
import { classHighlighter, type Tag } from "@lezer/highlight";
import { t } from "@/i18n";
import { phrases, theme } from "@/lib/codemirror";
import { noteSyntax } from "../grammar";
import { codeLanguage } from "../languages";
import { classifyUrl } from "../links";
import { isMod, searchTag } from "../open";
import { liveBlocks } from "./blocks";
import { linkAt, noteKeys } from "./commands";
import { completions, type SlashHooks } from "./complete";
import { liveHost, usage, type LiveHost } from "./host";
import { liveInline } from "./inline";

export const modeSlot = new Compartment();

/** The names of the colours only apply to the code blocks: the text gets its look from the preview. */
const style = (tags: readonly Tag[]) => classHighlighter.style(tags);
const codeColors = {
  style,
  scope: (type: NodeType) => type.prop(languageDataProp) !== commonmarkLanguage.data,
};
const sourceColors = { style };

/** A click follows what is drawn as a link; where the source is shown, only with Mod. */
const clicks = (live: boolean) =>
  EditorView.domEventHandlers({
    mousedown(e, view) {
      if (e.button !== 0) return false;
      const el = (e.target as Element).closest<HTMLElement>("[data-target], [data-link], [data-tag]");
      const at = view.posAtCoords({ x: e.clientX, y: e.clientY });
      const mod = isMod(e);
      if (!el || !view.contentDOM.contains(el) || el.closest(".md")) {
        const link = mod && at !== null ? linkAt(view.state, at) : null;
        if (!link) return false;
        view.state.facet(liveHost).follow(link, false);
        return true;
      }
      const { main } = view.state.selection;
      const line = view.state.doc.lineAt(view.posAtDOM(el));
      const editing = view.hasFocus && main.head >= line.from && main.head <= line.to && !!linkAt(view.state, main.head);
      if (!mod && (!live || editing)) return false;
      const { target, link, tag } = el.dataset;
      if (tag !== undefined) searchTag(tag);
      else view.state.facet(liveHost).follow(target !== undefined ? { type: "note", target } : classifyUrl(link!), mod && live);
      e.preventDefault();
      return true;
    },
  });

export const modeExtensions = (live: boolean): Extension => (live ? [liveBlocks, liveInline, clicks(true), syntaxHighlighting(codeColors)] : [clicks(false), syntaxHighlighting(sourceColors), EditorView.editorAttributes.of({ class: "cm-note-source" })]);

export function noteExtensions(host: LiveHost, live: boolean, hooks: SlashHooks): Extension[] {
  return [
    liveHost.of(host),
    usage,
    Prec.high(keymap.of(noteKeys)),
    markdown({ base: commonmarkLanguage, extensions: noteSyntax, codeLanguages: codeLanguage, completeHTMLTags: false }),
    history(),
    highlightSpecialChars(),
    drawSelection({ cursorBlinkRate: 0 }),
    dropCursor(),
    rectangularSelection(),
    crosshairCursor(),
    closeBrackets(),
    EditorState.allowMultipleSelections.of(true),
    EditorState.languageData.of(() => [{ closeBrackets: { brackets: ["(", "[", "{", '"', "`"] } }]),
    EditorState.tabSize.of(4),
    indentUnit.of("\t"),
    foldGutter({ openText: "\u2304", closedText: "\u203a" }),
    highlightSelectionMatches({ minSelectionLength: 3 }),
    search({ top: true }),
    completions(hooks),
    keymap.of([...closeBracketsKeymap, ...defaultKeymap, ...searchKeymap, ...historyKeymap, ...foldKeymap, ...completionKeymap]),
    theme,
    EditorView.lineWrapping,
    EditorView.editorAttributes.of({ class: "cm-note" }),
    EditorView.contentAttributes.of((view) => ({
      "aria-label": t("notes.editor.label"),
      spellcheck: "true",
      // With text selected, Mod+K makes a link; otherwise it still opens the palette (see Shell.vue).
      ...(view.state.selection.main.empty ? {} : { "data-keep-keys": "Mod+K" }),
    })),
    phrases(),
    modeSlot.of(modeExtensions(live)),
  ];
}
