/** CodeMirror with variables: marks, completion and the value on hover. */
import { autocompletion, type Completion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import type { Extension } from "@codemirror/state";
import { Decoration, hoverTooltip, MatchDecorator, ViewPlugin, type DecorationSet, type EditorView, type ViewUpdate } from "@codemirror/view";
import { t } from "@/i18n";
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { languageFor } from "@/lib/codemirror";
import { findVariable, matchVariables, variableAt, variableTokens } from "./variables";
import { originText, valueText } from "./variable-text";

export type EditorLanguage = ApiLanguage | "graphql";
const EXTENSIONS: Record<EditorLanguage, string> = { text: "", json: "json", xml: "xml", html: "html", javascript: "js", graphql: "graphql" };
export const editorLanguage = async (language: EditorLanguage): Promise<Extension> => (await languageFor(EXTENSIONS[language])) ?? [];

export interface VariableSource {
  list: () => readonly ApiVisibleVariable[];
  keys: () => ReadonlySet<string>;
}

/** Redraws when the variables change: dispatch it after they load. */
export function variableSupport(source: VariableSource): Extension {
  const known = Decoration.mark({ class: "cm-api-var" });
  const missing = Decoration.mark({ class: "cm-api-var cm-api-missing" });
  const matcher = new MatchDecorator({
    regexp: /\{\{([^{}\n]+)\}\}/g,
    decoration: (m) => (!source.list().length || findVariable(m[1].trim(), source.list(), source.keys()) ? known : missing),
  });
  const marks = ViewPlugin.fromClass(
    class {
      decorations: DecorationSet;
      seen = source.list();
      constructor(view: EditorView) {
        this.decorations = matcher.createDeco(view);
      }
      update(u: ViewUpdate) {
        if (this.seen === source.list()) this.decorations = matcher.updateDeco(u, this.decorations);
        else {
          this.seen = source.list();
          this.decorations = matcher.createDeco(u.view);
        }
      }
    },
    { decorations: (v) => v.decorations },
  );
  const hover = hoverTooltip((view, pos) => {
    const line = view.state.doc.lineAt(pos);
    // A minified body is a single line of megabytes.
    if (line.length > 50_000) return null;
    const token = variableTokens(line.text).find((x) => line.from + x.from <= pos && pos <= line.from + x.to);
    if (!token) return null;
    return {
      pos: line.from + token.from,
      end: line.from + token.to,
      above: true,
      create: () => {
        const found = findVariable(token.name, source.list(), source.keys());
        const dom = document.createElement("div");
        dom.className = "cm-api-tip";
        const value = dom.appendChild(document.createElement("div"));
        value.className = "cm-api-tip-value";
        value.textContent = found ? valueText(found) : t("api.pane.variable.missing", { name: token.name });
        if (found) dom.appendChild(document.createElement("div")).textContent = originText(found);
        return { dom };
      },
    };
  });
  return [marks, hover];
}

export function completeVariable(source: VariableSource) {
  return (context: CompletionContext): CompletionResult | null => {
    const line = context.state.doc.lineAt(context.pos);
    if (line.length > 50_000) return null;
    const spot = variableAt(line.text, context.pos - line.from);
    if (!spot) return null;
    const options = matchVariables(source.list(), spot.query, 200).map((v): Completion => ({
      label: v.key,
      detail: valueText(v).slice(0, 60),
      info: originText(v),
      apply: (view, _, from, to) => {
        const closed = view.state.sliceDoc(to, to + 2) === "}}";
        view.dispatch({ changes: { from, to, insert: v.key + (closed ? "" : "}}") }, selection: { anchor: from + v.key.length + 2 }, userEvent: "input.complete" });
      },
    }));
    return { from: line.from + spot.from, to: line.from + spot.to, options, filter: false };
  };
}
/** Only the variables; the scripts join it with that of the language. */
export const variableCompletion = (source: VariableSource) => autocompletion({ icons: false, override: [completeVariable(source)] });
