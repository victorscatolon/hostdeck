/** Mermaid on demand, with the colours of the app and nothing in the diagram that can act (ADR 0073). */
let engine: Promise<(typeof import("mermaid"))["default"]> | undefined;
let queue: Promise<unknown> = Promise.resolve();
let count = 0;

const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim();
function theme() {
  const [bg, raised, panel, text, muted, edge, accentSoft, prodSoft] = ["--bg", "--raised", "--panel", "--text", "--muted", "--edge", "--accent-soft", "--prod-soft"].map(token);
  return {
    background: bg,
    primaryColor: raised,
    primaryTextColor: text,
    primaryBorderColor: edge,
    secondaryColor: accentSoft,
    secondaryTextColor: text,
    tertiaryColor: panel,
    tertiaryTextColor: text,
    lineColor: muted,
    textColor: text,
    noteBkgColor: prodSoft,
    noteTextColor: text,
    noteBorderColor: edge,
    fontFamily: token("--font-sans"),
    fontSize: "13px",
  };
}

/** Draws in `host`, inside a shadow root: the styles of the diagram do not reach the app. */
export async function drawMermaid(code: string, host: HTMLElement, dark: boolean): Promise<void> {
  engine ??= import("mermaid").then((m) => m.default);
  const mermaid = await engine;
  const job = queue.then(async () => {
    const variables = { ...theme(), darkMode: dark };
    mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: "base", themeVariables: variables, maxTextSize: 50_000 });
    return (await mermaid.render(`md-diagram-${++count}`, code)).svg;
  });
  queue = job.catch(() => undefined);
  const svg = new DOMParser().parseFromString(await job, "text/html").querySelector("svg");
  if (!svg) throw new Error("empty diagram");
  // Strict still allows web links, which would replace the app in its own window.
  for (const el of [svg, ...svg.querySelectorAll("*")]) {
    if (/^(script|iframe|object|embed)$/i.test(el.localName)) el.remove();
    else for (const { name, value } of [...el.attributes]) if (/^on/i.test(name) || (/(^|:)(href|src)$/i.test(name) && !/^(#|data:image\/)/.test(value))) el.removeAttribute(name);
  }
  svg.style.maxWidth = "100%";
  svg.style.height = "auto";
  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });
  root.replaceChildren(document.adoptNode(svg));
}
