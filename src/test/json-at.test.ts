import { json } from "@codemirror/lang-json";
import { EditorState } from "@codemirror/state";
import { expect, it } from "vitest";
import { jsonAt } from "@/lib/json-at";

const DOC = JSON.stringify({ id: 9007, name: 'Ana "A"\nB', tags: ["x", { deep: true }], empty: {}, none: null }, null, 2);
/** The item of the line with this text. */
function on(text: string, doc = DOC, language = [json()]) {
  const state = EditorState.create({ doc, extensions: language });
  return jsonAt(state, doc.indexOf(text) + text.length);
}

it("gives the key, the value and both", () => {
  expect(on('"id"')).toEqual({ key: "id", value: "9007", text: '"id": 9007' });
  expect(on('"none"')).toEqual({ key: "none", value: "null", text: '"none": null' });
  // Text comes without quotes and escapes.
  expect(on('"name"')).toMatchObject({ key: "name", value: 'Ana "A"\nB' });
});
it("objects and lists come whole, without the indentation of their place", () => {
  const tags = '[\n  "x",\n  {\n    "deep": true\n  }\n]';
  expect(on('"tags"')).toEqual({ key: "tags", value: tags, text: `"tags": ${tags}` });
  // The line that closes it is the same item.
  expect(on("  ],")).toMatchObject({ key: "tags", value: tags });
  expect(on('"empty"')).toMatchObject({ key: "empty", value: "{}" });
  expect(on('    "x"')).toEqual({ key: null, value: "x", text: '"x"' });
  expect(on("{")).toEqual({ key: null, value: DOC, text: DOC });
});
it("a body cut in the middle still gives the key", () => {
  const cut = DOC.slice(0, DOC.indexOf('"deep"'));
  expect(on('"id"', cut)).toMatchObject({ key: "id", value: "9007" });
  expect(on('"tags"', cut)).toEqual({ key: "tags", value: null, text: '"tags": [' });
});
it("other text has none", () => {
  expect(on('"id"', DOC, [])).toBeNull();
  expect(jsonAt(EditorState.create({ doc: '{\n\n"a": 1}', extensions: [json()] }), 2)).toBeNull();
});
