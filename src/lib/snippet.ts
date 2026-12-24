export interface SnippetVar {
  name: string;
  initial: string;
}

const VAR = /\{\{\s*([\p{L}\p{N}_-]+)\s*(?::([^}]*))?\}\}/gu;

/** Variáveis na ordem em que aparecem; o primeiro valor padrão encontrado vence. */
export function snippetVars(body: string): SnippetVar[] {
  const found = new Map<string, string | undefined>();
  for (const m of body.matchAll(VAR)) {
    const initial = m[2] as string | undefined;
    if (!found.has(m[1]) || found.get(m[1]) === undefined) found.set(m[1], initial);
  }
  return [...found].map(([name, initial]) => ({ name, initial: initial ?? "" }));
}

export function fillSnippet(body: string, values: Record<string, string>): string {
  return body.replace(VAR, (whole: string, name: string) => (Object.hasOwn(values, name) ? values[name] : whole));
}
