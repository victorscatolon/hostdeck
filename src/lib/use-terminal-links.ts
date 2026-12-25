/** Ctrl+click on a file named in the output of a local terminal opens it at that line. */
import type { ILink, Terminal } from "@xterm/xterm";
import { terminalFile } from "@/ipc/commands";
import { openEditor } from "./actions";
import { fileMentions } from "./terminal-links";

interface Target {
  term: Terminal;
  /** Session and folder; `null` on a host, whose files are not here. */
  where: () => { id: string; cwd: string | null } | null;
  modifier: (e: MouseEvent) => boolean;
}

const KEEP = 5000;

export function useTerminalLinks({ term, where, modifier }: Target) {
  const known = new Map<string, { at: number; file: Promise<string | null> }>();
  /** Moving the mouse asks about the same line again and again. */
  function find(id: string, cwd: string | null, path: string) {
    const key = `${cwd ?? ""}\0${path}`;
    const now = Date.now();
    const old = known.get(key);
    if (old && now - old.at < KEEP) return old.file;
    if (known.size > 200) known.clear();
    const file = terminalFile(id, cwd, path).catch(() => null);
    known.set(key, { at: now, file });
    return file;
  }

  return term.registerLinkProvider({
    provideLinks(y, done) {
      const from = where();
      const buffer = term.buffer.active;
      if (!from || !buffer.getLine(y - 1)) return done(undefined);
      let first = y - 1;
      while (first > 0 && buffer.getLine(first)?.isWrapped) first--;
      let text = "";
      for (let row = first; row === first || buffer.getLine(row)?.isWrapped; row++) text += buffer.getLine(row)?.translateToString(false) ?? "";
      const point = (offset: number) => ({ x: (offset % term.cols) + 1, y: first + Math.floor(offset / term.cols) + 1 });
      const mentions = fileMentions(text.trimEnd());
      if (!mentions.length) return done(undefined);
      void Promise.all(
        mentions.map(async (m): Promise<ILink[]> => {
          const path = await find(from.id, from.cwd, m.path);
          if (!path) return [];
          return [
            {
              text: text.slice(m.start, m.end),
              range: { start: point(m.start), end: point(m.end - 1) },
              activate: (e) => {
                if (modifier(e)) openEditor({ side: { type: "local" }, path }, m.line);
              },
            },
          ];
        }),
      ).then((links) => done(links.flat()));
    },
  });
}
