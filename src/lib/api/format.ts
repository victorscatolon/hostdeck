/** Formatting without parsing into values: big numbers, repeated keys and `{{variables}}` stay as they are. */

const TOKEN = /"(?:[^"\\]|\\[\s\S])*"|\{\{[^{}]*\}\}|[{}[\],:]|[^\s{}[\],:"]+|"/y;

function tokens(text: string): string[] | null {
  const out: string[] = [];
  let at = 0;
  while (at < text.length) {
    if (/\s/.test(text[at])) {
      at++;
      continue;
    }
    TOKEN.lastIndex = at;
    const m = TOKEN.exec(text);
    if (!m || m[0] === '"') return null;
    out.push(m[0]);
    at += m[0].length;
  }
  return out;
}

/** `null` when the text is not JSON, apart from the variables. */
export function formatJson(text: string, indent = 2): string | null {
  const list = tokens(text);
  if (!list?.length) return null;
  const pad = (depth: number) => `\n${" ".repeat(indent * depth)}`;
  const stack: string[] = [];
  let out = "";
  /** What the grammar accepts next. */
  let want: "value" | "firstKey" | "key" | "colon" | "end" | "firstValue" = "value";
  for (const token of list) {
    const close = token === "}" || token === "]";
    if (close) {
      const opener = stack.pop();
      if (opener !== (token === "}" ? "{" : "[") || (want !== "end" && want !== (token === "}" ? "firstKey" : "firstValue"))) return null;
      out += (want === "end" ? pad(stack.length) : "") + token;
      want = "end";
    } else if (token === ",") {
      if (want !== "end" || !stack.length) return null;
      out += ",";
      want = stack.at(-1) === "{" ? "key" : "value";
      out += pad(stack.length);
    } else if (token === ":") {
      if (want !== "colon") return null;
      out += ": ";
      want = "value";
    } else {
      if (want === "end" || want === "colon") return null;
      if (want === "firstKey" || want === "firstValue") out += pad(stack.length);
      if (want === "firstKey" || want === "key") {
        if (!token.startsWith('"') && !token.startsWith("{{")) return null;
        out += token;
        want = "colon";
      } else if (token === "{" || token === "[") {
        stack.push(token);
        out += token;
        want = token === "{" ? "firstKey" : "firstValue";
      } else {
        if (!/^(?:"|\{\{|true$|false$|null$|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$)/.test(token)) return null;
        out += token;
        want = "end";
      }
    }
  }
  return stack.length || want !== "end" ? null : out;
}

/** Indents tags; `null` when they do not match. Text next to tags stays on the same line. */
export function formatXml(text: string, indent = 2): string | null {
  const parts = text.trim().match(/<!--[\s\S]*?-->|<!\[CDATA\[[\s\S]*?\]\]>|<\?[\s\S]*?\?>|<!(?:[^<>[]|\[[\s\S]*?\])*>|<\/?(?:[^<>"']|"[^"]*"|'[^']*')+>|[^<]+/g);
  if (!parts || parts.join("") !== text.trim() || !parts[0].startsWith("<")) return null;
  const lines: string[] = [];
  const open: { name: string; line: number; inline: boolean }[] = [];
  const add = (s: string, depth: number) => lines.push(" ".repeat(indent * depth) + s);
  for (const part of parts) {
    const inside = open.at(-1);
    if (part.startsWith("</")) {
      const top = open.pop();
      if (!top || top.name !== /^<\/\s*([^\s>]+)/.exec(part)?.[1]) return null;
      if (top.inline || lines.length - 1 === top.line) lines[lines.length - 1] += part;
      else add(part, open.length);
    } else if (/^<[^!?]/.test(part)) {
      if (inside?.inline) lines[lines.length - 1] += part;
      else add(part, open.length);
      if (!part.endsWith("/>")) open.push({ name: /^<\s*([^\s/>]+)/.exec(part)![1], line: lines.length - 1, inline: !!inside?.inline });
    } else if (part.startsWith("<!--") || part.startsWith("<!D") || part.startsWith("<?")) {
      if (inside?.inline) lines[lines.length - 1] += part;
      else add(part, open.length);
    } else if (part.trim()) {
      if (!inside) return null;
      lines[lines.length - 1] += inside.inline || lines.length - 1 === inside.line ? part : part.trim();
      inside.inline = true;
    } else if (inside?.inline) lines[lines.length - 1] += part;
  }
  return open.length ? null : lines.join("\n");
}
