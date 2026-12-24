/** Notes in the simulator: the commands of the Notes section, in memory. */
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteFormat } from "@/ipc/bindings/NoteFormat";
import type { NoteGraph } from "@/ipc/bindings/NoteGraph";
import type { NoteGraphOptions } from "@/ipc/bindings/NoteGraphOptions";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import type { NoteLinks } from "@/ipc/bindings/NoteLinks";
import type { NoteMatches } from "@/ipc/bindings/NoteMatches";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NoteOutgoing } from "@/ipc/bindings/NoteOutgoing";
import type { NoteTarget } from "@/ipc/bindings/NoteTarget";
import type { Note } from "@/ipc/bindings/Note";
import type { NotesTree } from "@/ipc/bindings/NotesTree";
import type { ObsidianConflict } from "@/ipc/bindings/ObsidianConflict";
import type { ObsidianImport } from "@/ipc/bindings/ObsidianImport";
import type { ObsidianIssue } from "@/ipc/bindings/ObsidianIssue";
import type { ObsidianPreview } from "@/ipc/bindings/ObsidianPreview";
import type { ObsidianReport } from "@/ipc/bindings/ObsidianReport";
import { type BaseItem, queryBase } from "./notes/base";
import { digest, mimeOf, newNotebook, samples } from "./notes/data";
import { escapeRegex, matchLines, type Parsed, parseNote, parseSearch, unique } from "./notes/text";

/* eslint-disable @typescript-eslint/no-explicit-any, @typescript-eslint/no-unsafe-return, @typescript-eslint/no-unsafe-argument, @typescript-eslint/no-unsafe-assignment, @typescript-eslint/no-unsafe-member-access, @typescript-eslint/no-unsafe-call */
type Args = Record<string, any>;
interface Host {
  emit: (event: string, payload: unknown) => void;
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
  job: (args: Args, unit: string, total: number) => Promise<void>;
  cancelled: (opId: string) => boolean;
  locked: () => boolean;
}
type ItemType = NoteItemRef["type"];
interface Entry {
  type: "note" | "file";
  id: string;
  folderId: string | null;
  /** What the interface shows. */
  path: string;
  /** How a link writes it: only Markdown leaves the extension out. */
  full: string;
}
interface Index {
  byPath: Map<string, Entry>;
  byName: Map<string, Entry[]>;
  byId: Map<string, Entry>;
}

const EXT: Record<NoteFormat, string> = { markdown: "md", canvas: "canvas", base: "base" };
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const fold = (s: string) => s.toLowerCase();
const baseOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
const folderOf = (path: string) => path.slice(0, Math.max(0, path.lastIndexOf("/")));
const encoder = new TextEncoder();

export function notesMock({ emit, fail, job, cancelled, locked }: Host) {
  const params = new URLSearchParams(location.search);
  const state = samples(params.has("empty"), Number(params.get("notes") ?? 0));
  const pending = new Set<string>();
  let failure: ErrorCode | null = null;
  let structure = 0;
  let next = 1;
  const newId = (kind: string) => `${kind}-new-${next++}`;

  const changed = (trees: string[], notes: string[] = [], notebooks = false) => {
    if (trees.length) structure++;
    setTimeout(() => emit("notes:changed", { trees: [...new Set(trees)], notes, notebooks }));
  };
  const noteOf = (id: string): Note => state.notes.find((n) => n.id === id) ?? fail("notFound");
  const fileOf = (id: string): NoteFile => state.files.find((f) => f.id === id) ?? fail("notFound");
  const folderById = (id: string): NoteFolder => state.folders.find((f) => f.id === id) ?? fail("notFound");
  const notebookOf = (id: string) => state.notebooks.find((n) => n.id === id) ?? fail("notFound");
  const revisionOf = (body: string) => digest(encoder.encode(body)).slice(0, 32);

  const parsed = new Map<string, { body: string; value: Parsed }>();
  const parsedOf = (n: Note): Parsed => {
    const known = parsed.get(n.id);
    if (known?.body === n.body) return known.value;
    const value = parseNote(n.format, n.body);
    parsed.set(n.id, { body: n.body, value });
    return value;
  };

  let paths = { structure: -1, folders: new Map<string, string>() };
  const folderPath = (id: string | null): string => {
    if (!id) return "";
    if (paths.structure !== structure) paths = { structure, folders: new Map() };
    const known = paths.folders.get(id);
    if (known !== undefined) return known;
    const folder = state.folders.find((f) => f.id === id);
    paths.folders.set(id, folder?.name ?? "");
    const parent = folder ? folderPath(folder.parentId) : "";
    const path = parent ? `${parent}/${folder!.name}` : (folder?.name ?? "");
    paths.folders.set(id, path);
    return path;
  };
  const pathOf = (x: { folderId: string | null; name: string }) => {
    const folder = folderPath(x.folderId);
    return folder ? `${folder}/${x.name}` : x.name;
  };
  const metaOf = (n: Note): NoteMeta => {
    const { tags, aliases } = parsedOf(n);
    return { id: n.id, notebookId: n.notebookId, folderId: n.folderId, name: n.name, path: pathOf(n), format: n.format, createdAt: n.createdAt, updatedAt: n.updatedAt, trashedAt: n.trashedAt, size: n.body.length, tags, aliases };
  };
  const live = (notebookId: string | null) => state.notes.filter((n) => n.trashedAt === null && (notebookId === null || n.notebookId === notebookId));

  // Links
  const indexes = new Map<string, { structure: number; index: Index }>();
  const indexOf = (notebookId: string): Index => {
    const known = indexes.get(notebookId);
    if (known?.structure === structure) return known.index;
    const index: Index = { byPath: new Map(), byName: new Map(), byId: new Map() };
    const add = (e: Entry) => {
      index.byId.set(e.id, e);
      if (!index.byPath.has(fold(e.full))) index.byPath.set(fold(e.full), e);
      const name = fold(baseOf(e.full));
      index.byName.set(name, [...(index.byName.get(name) ?? []), e]);
    };
    for (const n of live(notebookId)) add({ type: "note", id: n.id, folderId: n.folderId, path: pathOf(n), full: n.format === "markdown" ? pathOf(n) : `${pathOf(n)}.${EXT[n.format]}` });
    for (const f of state.files) if (f.notebookId === notebookId && f.trashedAt === null) add({ type: "file", id: f.id, folderId: f.folderId, path: pathOf(f), full: pathOf(f) });
    for (const list of index.byName.values()) list.sort((a, b) => a.full.length - b.full.length || a.full.localeCompare(b.full));
    indexes.set(notebookId, { structure, index });
    return index;
  };
  const normalize = (from: string, path: string) => {
    const out = from ? from.split("/") : [];
    for (const part of path.split("/")) {
      if (part === "..") out.pop();
      else if (part && part !== ".") out.push(part);
    }
    return out.join("/");
  };
  const decoded = (path: string) => {
    try {
      return decodeURIComponent(path);
    } catch {
      // A literal percent sign.
      return path;
    }
  };
  const lookup = (notebookId: string, from: Entry | undefined, written: string): Entry | undefined => {
    let path = fold(decoded(written.trim()).replace(/\.md$/i, ""));
    if (!path) return from;
    const index = indexOf(notebookId);
    const here = from ? fold(folderOf(from.full)) : "";
    if (/^\.{1,2}\//.test(path)) return index.byPath.get(normalize(here, path));
    path = path.replace(/^\//, "");
    const exact = index.byPath.get(path);
    if (exact && path.includes("/")) return exact;
    const all = (index.byName.get(baseOf(path)) ?? []).filter((e) => fold(e.full) === path || fold(e.full).endsWith(`/${path}`));
    return all.find((e) => fold(folderOf(e.full)) === here) ?? exact ?? all[0];
  };
  const plain = (s: string) => fold(s).replace(/[[\]#|^:%*`~=\\]/g, " ").replace(/\s+/g, " ").trim();
  const resolve = (notebookId: string, fromId: string | null, target: string): NoteTarget | null => {
    const cut = target.indexOf("#");
    const subpath = cut < 0 ? null : target.slice(cut);
    const entry = lookup(notebookId, fromId ? indexOf(notebookId).byId.get(fromId) : undefined, cut < 0 ? target : target.slice(0, cut));
    if (!entry) return null;
    let subpathFound = true;
    if (subpath && entry.type === "note" && noteOf(entry.id).format === "base") subpathFound = fold(noteOf(entry.id).body).includes(`name: ${fold(subpath.slice(1))}\n`);
    else if (subpath && entry.type === "note") {
      const { headings, blocks } = parsedOf(noteOf(entry.id)).anchors;
      const last = subpath.slice(subpath.lastIndexOf("#") + 1);
      subpathFound = last.startsWith("^") ? blocks.some((b) => fold(b.id) === fold(last.slice(1))) : headings.some((h) => plain(h.text) === plain(last));
    }
    return { item: { type: entry.type, id: entry.id }, path: entry.path, subpath, subpathFound };
  };
  const pathPart = (target: string) => (target.includes("#") ? target.slice(0, target.indexOf("#")) : target);
  const resolvedCache = new Map<string, { body: string; structure: number; entries: (Entry | undefined)[] }>();
  /** Destination of each of `parsedOf(n).links`. */
  const destinations = (n: Note) => {
    const known = resolvedCache.get(n.id);
    if (known?.body === n.body && known.structure === structure) return known.entries;
    const from = indexOf(n.notebookId).byId.get(n.id);
    const entries = parsedOf(n).links.map((l) => lookup(n.notebookId, from, pathPart(l.target)));
    resolvedCache.set(n.id, { body: n.body, structure, entries });
    return entries;
  };
  const linkText = (notebookId: string, from: string | null, id: string): string => {
    const index = indexOf(notebookId);
    const entry = index.byId.get(id) ?? fail("notFound");
    const short = baseOf(entry.full);
    return lookup(notebookId, from ? index.byId.get(from) : undefined, short)?.id === id ? short : entry.full;
  };

  // Changes
  /** As the core does: without `force`, one version every five minutes, and a hundred at most. */
  const keepVersion = (n: Note, force: boolean) => {
    const own = state.versions.filter((v) => v.noteId === n.id);
    const last = own.at(-1);
    if (!n.body || (!force && last && Date.now() - last.at < 300_000)) return;
    state.versions.push({ id: newId("v"), noteId: n.id, at: Date.now(), body: n.body });
    if (own.length >= 100) state.versions = state.versions.filter((v) => v !== own[0]);
  };
  const setBody = (n: Note, body: string, force = false) => {
    keepVersion(n, force);
    const before = metaOf(n);
    n.body = body;
    n.updatedAt = Date.now();
    const after = metaOf(n);
    return JSON.stringify([before.tags, before.aliases]) !== JSON.stringify([after.tags, after.aliases]);
  };
  /** Runs a change of names or places and rewrites the links that it broke. */
  const keepingLinks = (notebookId: string, update: boolean, change: () => void): number => {
    const before = update ? live(notebookId).map((n) => ({ n, entries: destinations(n) })) : [];
    change();
    structure++;
    const rewritten: string[] = [];
    for (const { n, entries } of before) {
      const { links } = parsedOf(n);
      const now = destinations(n);
      const index = indexOf(notebookId);
      let body = n.body;
      for (const [i, link] of [...links.entries()].toSorted((a, b) => b[1].at - a[1].at)) {
        const old = pathPart(link.target);
        const target = entries[i] && index.byId.get(entries[i].id);
        if (!target || !old) continue;
        const withExt = target.type === "note" && noteOf(target.id).format === "markdown" ? `${target.full}.md` : target.full;
        if (link.kind === "canvas" ? old === withExt : now[i]?.id === target.id && fold(baseOf(decoded(old)).replace(/\.md$/i, "")) === fold(baseOf(target.full))) continue;
        const text = link.kind === "canvas" ? JSON.stringify(withExt).slice(1, -1) : link.kind === "markdown" ? encodeURI(withExt) : linkText(notebookId, n.id, target.id);
        body = body.slice(0, link.at) + text + body.slice(link.at + old.length);
      }
      if (body === n.body) continue;
      setBody(n, body, true);
      rewritten.push(n.id);
    }
    changed([notebookId], rewritten);
    return rewritten.length;
  };
  const checkName = (name: string) => {
    const clean = name.trim();
    if (!clean || /[\\/:*?"<>|#^[\]]/.test(clean) || clean.startsWith(".")) fail("invalidInput", "name");
    return clean;
  };
  const taken = (type: ItemType, notebookId: string, folderId: string | null, name: string, format?: NoteFormat, except?: string) => {
    const same = (x: { id: string; notebookId: string; name: string }, parent: string | null) => x.id !== except && x.notebookId === notebookId && parent === folderId && fold(x.name) === fold(name);
    if (type === "folder") return state.folders.some((f) => same(f, f.parentId));
    if (type === "file") return state.files.some((f) => f.trashedAt === null && same(f, f.folderId));
    return state.notes.some((n) => n.trashedAt === null && n.format === format && same(n, n.folderId));
  };
  const freeName = (type: ItemType, notebookId: string, folderId: string | null, name: string, format?: NoteFormat, except?: string) => {
    const dot = type === "file" ? name.lastIndexOf(".") : -1;
    const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
    let out = name;
    for (let i = 1; taken(type, notebookId, folderId, out, format, except); i++) out = `${stem} ${i}${ext}`;
    return out;
  };
  const inside = (id: string): Set<string> => {
    const out = new Set([id]);
    for (let size = 0; size !== out.size; ) {
      size = out.size;
      for (const f of state.folders) if (f.parentId && out.has(f.parentId)) out.add(f.id);
    }
    return out;
  };
  const ownerOf = (item: NoteItemRef) => (item.type === "folder" ? folderById(item.id) : item.type === "file" ? fileOf(item.id) : noteOf(item.id)).notebookId;
  const ensureFolder = (notebookId: string, path: string): NoteFolder | null => {
    let folder = null as NoteFolder | null;
    let created = false;
    for (const name of path.split("/").filter(Boolean)) {
      const parentId: string | null = folder?.id ?? null;
      let child: NoteFolder | undefined = state.folders.find((f) => f.notebookId === notebookId && f.parentId === parentId && fold(f.name) === fold(name));
      if (!child) {
        child = { id: newId("f"), notebookId, parentId, name: checkName(name) };
        state.folders.push(child);
        created = true;
      }
      folder = child;
    }
    if (created) changed([notebookId]);
    return folder;
  };
  const createNote = (notebookId: string, folderId: string | null, name: string, format: NoteFormat, body: string): Note => {
    notebookOf(notebookId);
    if (folderId) folderById(folderId);
    const n: Note = { id: newId("n"), notebookId, folderId, name: freeName("note", notebookId, folderId, checkName(name), format), format, body, createdAt: Date.now(), updatedAt: Date.now(), trashedAt: null };
    state.notes.push(n);
    changed([notebookId], [n.id]);
    return n;
  };
  const addFile = (notebookId: string, folderId: string | null, name: string, data: Uint8Array): NoteFile => {
    notebookOf(notebookId);
    const contentId = digest(encoder.encode(`${Date.now()}${next}`)).slice(0, 32);
    const file: NoteFile = { id: newId("a"), notebookId, folderId, name: freeName("file", notebookId, folderId, checkName(name)), mime: mimeOf(name), size: data.length, contentId, sha256: digest(data), createdAt: Date.now(), trashedAt: null };
    state.contents.set(contentId, new Uint8Array(data));
    state.files.push(file);
    changed([notebookId]);
    return file;
  };
  const docOf = (n: Note) => ({ meta: metaOf(n), body: n.body, revision: revisionOf(n.body) });

  const search = (notebookId: string | null, query: string): NoteMatches[] => {
    if (!query.trim()) return [];
    let run: ReturnType<typeof parseSearch>;
    try {
      run = parseSearch(query);
    } catch (e) {
      return fail("invalidInput", e instanceof Error ? e.message : "query");
    }
    return live(notebookId)
      .toSorted((a, b) => b.updatedAt - a.updatedAt)
      .flatMap((n) => {
        const spans = run({ path: `${pathOf(n)}${n.format === "markdown" ? "" : `.${EXT[n.format]}`}`, body: n.body, parsed: parsedOf(n) });
        return spans ? [{ noteId: n.id, ...matchLines(n.body, spans) }] : [];
      });
  };
  const graph = (notebookId: string, o: NoteGraphOptions): NoteGraph => {
    const nodes: NoteGraph["nodes"] = [];
    const at = new Map<string, number>();
    const edges = new Map<string, [number, number]>();
    const put = (key: string, node: () => NoteGraph["nodes"][number]) => {
      if (!at.has(key)) at.set(key, nodes.push(node()) - 1);
      return at.get(key)!;
    };
    const allowed = o.query.trim() ? new Set(search(notebookId, o.query).map((m) => m.noteId)) : null;
    if (o.center) allowed?.add(o.center);
    const notes = live(notebookId).filter((n) => !allowed || allowed.has(n.id));
    for (const n of notes) put(n.id, () => ({ id: n.id, kind: "note", label: n.name, path: pathOf(n) }));
    if (o.files) for (const f of state.files) if (f.notebookId === notebookId && f.trashedAt === null) put(f.id, () => ({ id: f.id, kind: "file", label: f.name, path: pathOf(f) }));
    for (const n of notes) {
      const from = at.get(n.id)!;
      const join = (to: number | undefined) => to !== undefined && to !== from && edges.set(`${Math.min(from, to)},${Math.max(from, to)}`, [from, to]);
      const { links, tags } = parsedOf(n);
      for (const [i, entry] of destinations(n).entries()) {
        const target = pathPart(links[i].target);
        if (entry) join(at.get(entry.id));
        else if (o.unresolved && target) join(put(`?${fold(target)}`, () => ({ id: target, kind: "unresolved", label: baseOf(target), path: "" })));
      }
      if (o.tags) for (const tag of tags) join(put(`#${fold(tag)}`, () => ({ id: tag, kind: "tag", label: `#${tag}`, path: "" })));
    }
    let keep = new Set(nodes.keys());
    const list = [...edges.values()];
    if (o.center) {
      const center = at.get(o.center);
      keep = new Set(center === undefined ? [] : [center]);
      for (let d = 0; d < Math.max(1, o.depth); d++) {
        const near = new Set(keep);
        for (const [a, b] of list) {
          if (near.has(a)) keep.add(b);
          if (near.has(b)) keep.add(a);
        }
      }
    } else if (!o.orphans) keep = new Set(list.flat());
    const order = [...keep].toSorted((a, b) => a - b);
    const place = new Map(order.map((old, i) => [old, i]));
    return { nodes: order.map((i) => nodes[i]), edges: list.flatMap(([a, b]): [number, number][] => (place.has(a) && place.has(b) ? [[place.get(a)!, place.get(b)!]] : [])) };
  };
  const baseItems = (notebookId: string): BaseItem[] => {
    const file = (x: { name: string; folderId: string | null; size: number; createdAt: number; updatedAt: number }, ext: string) => {
      const name = ext && x.name.endsWith(`.${ext}`) ? x.name.slice(0, -ext.length - 1) : x.name;
      return { name, basename: name, folder: folderPath(x.folderId), path: `${folderPath(x.folderId) ? `${folderPath(x.folderId)}/` : ""}${name}.${ext}`, ext, size: x.size, ctime: new Date(x.createdAt).toISOString(), mtime: new Date(x.updatedAt).toISOString() };
    };
    return [
      ...live(notebookId).map((n): BaseItem => {
        const { props, tags, aliases } = parsedOf(n);
        const links = destinations(n).flatMap((e) => (e ? [e.full] : []));
        return { item: { type: "note", id: n.id }, props, file: { ...file({ ...n, size: n.body.length }, EXT[n.format]), tags, aliases, links } };
      }),
      ...state.files.filter((f) => f.notebookId === notebookId && f.trashedAt === null).map((f): BaseItem => ({ item: { type: "file", id: f.id }, props: {}, file: { ...file({ ...f, updatedAt: f.createdAt }, f.name.slice(f.name.lastIndexOf(".") + 1)), tags: [], links: [] } })),
    ];
  };
  const kindOf = (values: unknown[]): string => {
    const all = (test: (v: unknown) => boolean) => values.length > 0 && values.every(test);
    if (all((v) => typeof v === "boolean")) return "checkbox";
    if (all((v) => typeof v === "number")) return "number";
    if (values.some(Array.isArray)) return "list";
    if (all((v) => typeof v === "string" && /^\d{4}-\d\d-\d\d$/.test(v))) return "date";
    if (all((v) => typeof v === "string" && /^\d{4}-\d\d-\d\dT[\d:]+$/.test(v))) return "datetime";
    return "text";
  };

  // Obsidian. The vault shares two notes with the sample notebook: one equal, one different.
  const same = state.notes.find((n) => n.id === "n-bastion")?.body ?? "# Bastion\n";
  const vaultNotes: [string, NoteFormat, string][] = [
    ["Welcome", "markdown", "# Welcome\n\nThis text comes from Obsidian. See [[Networks]].\n"],
    ["Bastion", "markdown", same],
    ["Networks", "markdown", "---\ntags: [network]\n---\n# Networks\n\nThe office uses 10.8.0.0/16. Names are in [[DNS]].\n\n![[plan.txt]]\n"],
    ["Network/DNS", "markdown", "# DNS\n\nInternal zone of the [[Networks|office]].\n\n```dataview\nLIST FROM #network\n```\n"],
    ["Network/Diagram", "canvas", '{"nodes":[{"id":"a","type":"file","file":"Networks.md","x":0,"y":0,"width":300,"height":200}],"edges":[]}'],
  ];
  const PLAN = "10.8.0.0/16 office\n10.20.0.0/16 production\n";
  const issues: ObsidianIssue[] = [
    { kind: "pluginSyntax", path: "Network/DNS.md", detail: "dataview" },
    { kind: "encoding", path: "Old/notes-1998.md", detail: "" },
    { kind: "tooLarge", path: "Videos/tour.mp4", detail: "734003200" },
    { kind: "symlink", path: "Shared", detail: "" },
    { kind: "setting", path: ".obsidian/community-plugins.json", detail: "dataview" },
  ];
  const existing = (notebookId: string | null, path: string, format: NoteFormat) => live(notebookId).find((n) => notebookId !== null && n.format === format && fold(pathOf(n)) === fold(path));
  const runImport = async (a: Args): Promise<ObsidianReport> => {
    const o = a.options as ObsidianImport;
    await job(a, "files", vaultNotes.length + 1);
    let notebookId = o.notebookId;
    if (!notebookId) {
      notebookId = newId("nb");
      state.notebooks.push(newNotebook({ id: notebookId, name: o.name.trim() || "Vault", sort: state.notebooks.length, ...(o.settings ? { dailyFolder: "Journal", dailyFormat: "YYYY/MM/YYYY-MM-DD" } : {}) }));
    }
    const report: ObsidianReport = { notebookId, notes: 0, files: 0, folders: 0, skipped: 0, issues, moreIssues: 0 };
    const folders = state.folders.length;
    const act = (old: Note, body: string): ObsidianConflict | "same" => (old.body === body ? "same" : o.conflict);
    for (const [path, format, body] of vaultNotes) {
      const old = existing(notebookId, path, format);
      const action = old ? act(old, body) : "keepBoth";
      if (old && action === "replace") setBody(old, body, true);
      else if (action === "keepBoth") createNote(notebookId, ensureFolder(notebookId, folderOf(path))?.id ?? null, baseOf(path), format, body);
      else {
        report.skipped++;
        continue;
      }
      report.notes++;
    }
    if (o.attachments && !state.files.some((f) => f.notebookId === notebookId && f.name === "plan.txt")) {
      addFile(notebookId, ensureFolder(notebookId, "Attachments")?.id ?? null, "plan.txt", encoder.encode(PLAN));
      report.files++;
    }
    report.folders = state.folders.length - folders;
    changed([notebookId], live(notebookId).map((n) => n.id), true);
    return report;
  };

  const commands: Record<string, (a: Args, headers: Record<string, string>) => unknown> = {
    notebook_list: () => state.notebooks.toSorted((a, b) => a.sort - b.sort || a.name.localeCompare(b.name)),
    notebook_save: (a) => {
      if (!a.value.name.trim()) fail("invalidInput", "name");
      const saved = { ...a.value, id: a.value.id || newId("nb") };
      const at = state.notebooks.findIndex((n) => n.id === saved.id);
      if (at < 0) state.notebooks.push(saved);
      else state.notebooks[at] = saved;
      changed([], [], true);
      return saved;
    },
    notebook_delete: (a) => {
      notebookOf(a.id);
      state.notebooks = state.notebooks.filter((n) => n.id !== a.id);
      state.folders = state.folders.filter((f) => f.notebookId !== a.id);
      state.notes = state.notes.filter((n) => n.notebookId !== a.id);
      state.files = state.files.filter((f) => f.notebookId !== a.id);
      changed([a.id], [], true);
    },
    notes_tree: (a): NotesTree => ({
      folders: state.folders.filter((f) => f.notebookId === a.notebookId),
      notes: state.notes.filter((n) => n.notebookId === a.notebookId).map(metaOf),
      files: state.files.filter((f) => f.notebookId === a.notebookId),
    }),
    note_get: (a) => docOf(noteOf(a.id)),
    note_create: (a) => docOf(createNote(a.notebookId, a.folderId, a.name, a.format, a.body)),
    note_save: async (a) => {
      await wait(20);
      if (failure) fail(failure);
      const n = noteOf(a.id);
      if (revisionOf(n.body) !== a.revision) fail("remoteChanged");
      if (n.body !== a.body) {
        const tree = setBody(n, a.body);
        changed(tree ? [n.notebookId] : [], [n.id]);
      }
      return { revision: revisionOf(n.body), updatedAt: n.updatedAt };
    },
    note_folder_ensure: (a) => ensureFolder(a.notebookId, a.path),
    notes_rename: (a) => {
      const item = a.item as NoteItemRef;
      const name = checkName(a.name);
      const target = item.type === "folder" ? folderById(item.id) : item.type === "file" ? fileOf(item.id) : noteOf(item.id);
      const parent = "parentId" in target ? target.parentId : target.folderId;
      if (taken(item.type, target.notebookId, parent, name, "format" in target ? target.format : undefined, target.id)) fail("alreadyExists", name);
      return keepingLinks(target.notebookId, a.updateLinks, () => (target.name = name));
    },
    notes_move: (a) => {
      const items = a.items as NoteItemRef[];
      const folderId = a.folderId as string | null;
      if (!items.length) return 0;
      for (const i of items) if (i.type === "folder" && folderId && inside(i.id).has(folderId)) fail("invalidInput", "a folder cannot go into itself");
      return keepingLinks(ownerOf(items[0]), true, () => {
        for (const i of items) {
          if (i.type === "folder") {
            const f = folderById(i.id);
            f.name = freeName("folder", f.notebookId, folderId, f.name, undefined, f.id);
            f.parentId = folderId;
          } else {
            const x = i.type === "file" ? fileOf(i.id) : noteOf(i.id);
            x.name = freeName(i.type, x.notebookId, folderId, x.name, "format" in x ? x.format : undefined, x.id);
            x.folderId = folderId;
          }
        }
      });
    },
    notes_trash: (a) => {
      const trees: string[] = [];
      for (const i of a.items as NoteItemRef[]) {
        trees.push(ownerOf(i));
        if (i.type !== "folder") (i.type === "file" ? fileOf(i.id) : noteOf(i.id)).trashedAt = Date.now();
        else {
          const gone = inside(i.id);
          for (const x of [...state.notes, ...state.files]) if (x.folderId && gone.has(x.folderId)) x.trashedAt ??= Date.now();
          state.folders = state.folders.filter((f) => !gone.has(f.id));
        }
      }
      changed(trees);
    },
    notes_restore: (a) => {
      const trees: string[] = [];
      if (a.folderId) folderById(a.folderId);
      for (const i of a.items as NoteItemRef[]) {
        if (i.type === "folder") continue;
        const x = i.type === "file" ? fileOf(i.id) : noteOf(i.id);
        if (a.folderId) x.folderId = a.folderId;
        else if (!state.folders.some((f) => f.id === x.folderId)) x.folderId = null;
        x.name = freeName(i.type, x.notebookId, x.folderId, x.name, "format" in x ? x.format : undefined, x.id);
        x.trashedAt = null;
        trees.push(x.notebookId);
      }
      changed(trees);
    },
    notes_purge: (a) => {
      const items = a.items as NoteItemRef[];
      const trees = items.map(ownerOf);
      const gone = new Set(items.map((i) => i.id));
      state.notes = state.notes.filter((n) => !gone.has(n.id) || n.trashedAt === null);
      state.files = state.files.filter((f) => !gone.has(f.id) || f.trashedAt === null);
      changed(trees);
    },
    note_links: (a): NoteLinks => {
      const n = noteOf(a.id);
      const outgoing = new Map<string, NoteOutgoing>();
      for (const l of parsedOf(n).links) {
        const key = `${l.embed}${l.target}`;
        const known = outgoing.get(key);
        if (known) known.count++;
        else outgoing.set(key, { target: l.target, resolved: resolve(n.notebookId, n.id, l.target), embed: l.embed, count: 1 });
      }
      const backlinks = live(n.notebookId).flatMap((from): NoteMatches[] => {
        if (from.id === n.id) return [];
        const { links } = parsedOf(from);
        const spans = destinations(from).flatMap((e, i): [number, number][] => (e?.id === n.id ? [[links[i].at, links[i].at + links[i].target.length]] : []));
        return spans.length ? [{ noteId: from.id, ...matchLines(from.body, spans) }] : [];
      });
      return { outgoing: [...outgoing.values()], backlinks };
    },
    note_unlinked: (a): NoteMatches[] => {
      const n = noteOf(a.id);
      const names = [n.name, ...parsedOf(n).aliases].map(escapeRegex).join("|");
      const regex = new RegExp(`(?<![\\p{L}\\p{N}_])(?:${names})(?![\\p{L}\\p{N}_])`, "giu");
      return live(n.notebookId).flatMap((from) => {
        const spans = from.id === n.id ? [] : [...parsedOf(from).prose.matchAll(regex)].map((m): [number, number] => [m.index, m.index + m[0].length]);
        return spans.length ? [{ noteId: from.id, ...matchLines(from.body, spans) }] : [];
      });
    },
    note_anchors: (a) => parsedOf(noteOf(a.id)).anchors,
    notes_resolve: (a) => (a.targets as string[]).map((t) => resolve(a.notebookId, a.from, t)),
    notes_link_text: (a) => linkText(ownerOf(a.item), a.from, a.item.id),
    notes_tags: (a) => {
      const count = new Map<string, { name: string; count: number }>();
      for (const n of live(a.notebookId)) for (const name of parsedOf(n).tags) {
        const known = count.get(fold(name));
        if (known) known.count++;
        else count.set(fold(name), { name, count: 1 });
      }
      return [...count.values()].toSorted((x, y) => x.name.localeCompare(y.name));
    },
    notes_properties: (a) => {
      const { propertyTypes } = notebookOf(a.notebookId);
      const found = new Map<string, unknown[]>();
      for (const n of live(a.notebookId)) for (const [name, value] of Object.entries(parsedOf(n).props)) found.set(name, [...(found.get(name) ?? []), value]);
      return [...found].map(([name, values]) => ({ name, kind: propertyTypes[name] ?? (name === "tags" ? "tags" : name === "aliases" ? "list" : kindOf(values.filter((v) => v !== null))), count: values.length })).toSorted((x, y) => x.name.localeCompare(y.name));
    },
    notes_property_values: (a) => {
      const values = live(a.notebookId).flatMap((n) => [parsedOf(n).props[a.name]].flat(2));
      return unique(values.filter((v) => typeof v === "string" || typeof v === "number" || typeof v === "boolean").map(String)).toSorted((x, y) => x.localeCompare(y));
    },
    notes_search: async (a) => (await wait(30), search(a.notebookId, a.query).slice(0, a.limit)),
    notes_graph: (a) => graph(a.notebookId, a.options),
    notes_for_entity: (a) => {
      const link = new RegExp(`hostdeck://${escapeRegex(a.kind)}/${escapeRegex(a.id)}(?![\\w-])`);
      return live(null).filter((n) => link.test(n.body)).map(metaOf);
    },
    notes_base_query: (a) => {
      const items = baseItems(a.notebookId);
      try {
        return queryBase(a.source, a.view, items.find((i) => i.item.id === a.context) ?? null, items);
      } catch (e) {
        return fail("invalidInput", e instanceof Error ? e.message : "base");
      }
    },
    note_file_add: (a, headers) => {
      const read = (name: string) => (headers[name] ? decodeURIComponent(headers[name]) : null);
      return addFile(read("x-notebook") ?? "", read("x-folder"), read("x-name") ?? "", a as unknown as Uint8Array);
    },
    note_file_add_path: (a) => addFile(a.notebookId, a.folderId, (a.path as string).split(/[\\/]/).at(-1)!, encoder.encode(`Content of ${a.path as string}\n`)),
    note_file_read: async (a) => {
      await wait(20);
      const { contentId } = fileOf(a.id);
      const data = state.contents.get(contentId);
      if (!data || pending.has(contentId)) return fail("notFound", "", "contentPending");
      return data.slice().buffer;
    },
    note_file_export: (a) => {
      if (pending.has(fileOf(a.id).contentId)) fail("notFound", "", "contentPending");
    },
    note_versions: (a) => state.versions.filter((v) => v.noteId === a.id).map((v) => ({ id: v.id, at: v.at, size: v.body.length })).toSorted((x, y) => y.at - x.at),
    note_version_keep: (a) => keepVersion(noteOf(a.id), true),
    note_version: (a) => (state.versions.find((v) => v.id === a.versionId) ?? fail("notFound")).body,
    obsidian_vaults: () => (params.has("noimport") ? [] : [{ name: "Work vault", path: "C:\\Users\\alex\\Documents\\Work vault" }, { name: "Home", path: "D:\\Notes\\Home" }]),
    obsidian_preview: async (a): Promise<ObsidianPreview> => {
      for (let i = 0; i < 4; i++) {
        await wait(80);
        if (cancelled(a.opId)) fail("cancelled");
      }
      if (/missing/i.test(a.path)) fail("notFound", a.path);
      const old = vaultNotes.map(([path, format, body]) => ({ body, note: existing(a.notebookId, path, format) }));
      const plan = a.notebookId !== null && state.files.some((f) => f.notebookId === a.notebookId && f.name === "plan.txt");
      return {
        path: a.path, name: (a.path as string).split(/[\\/]/).filter(Boolean).at(-1) ?? "", isVault: !/plain/i.test(a.path),
        notes: vaultNotes.filter((n) => n[1] === "markdown").length, canvases: 1, bases: 0, files: 1, folders: 2, bytes: 48_213,
        added: old.filter((o) => !o.note).length + (plan ? 0 : 1), changed: old.filter((o) => o.note && o.note.body !== o.body).length, unchanged: old.filter((o) => o.note?.body === o.body).length + (plan ? 1 : 0),
        issues, moreIssues: 3,
      };
    },
    obsidian_import: runImport,
    notes_export: async (a): Promise<ObsidianReport> => {
      if (/full/i.test(a.path)) fail("alreadyExists", a.path);
      const files = state.files.filter((f) => f.notebookId === a.notebookId && f.trashedAt === null);
      const notes = live(a.notebookId);
      await job(a, "files", notes.length + files.length);
      const missing = files.filter((f) => pending.has(f.contentId));
      return { notebookId: a.notebookId, notes: notes.length, files: files.length - missing.length, folders: state.folders.filter((f) => f.notebookId === a.notebookId).length, skipped: missing.length, issues: missing.map((f) => ({ kind: "unreadable", path: pathOf(f), detail: "contentPending" })), moreIssues: 0 };
    },
  };

  const find = <T extends { id: string; name: string }>(list: T[], ref: string): T => list.find((x) => x.id === ref) ?? list.find((x) => x.name === ref) ?? fail("notFound", ref);
  return {
    /** `undefined` when the command is not of the notes. */
    run(cmd: string, args: Args, headers: Record<string, string> = {}): Promise<{ value: unknown }> | undefined {
      const command = commands[cmd];
      if (!command) return undefined;
      return (async () => {
        if (locked()) fail("vaultLocked");
        const value = await command(args, headers);
        return { value: value instanceof ArrayBuffer ? value : structuredClone(value) };
      })();
    },
    /** `__mock.notes`: what the smoke test does behind the interface. Notes and files by id or name. */
    control: {
      get: (ref: string) => structuredClone(find(state.notes, ref)),
      list: () => state.notes.map((n) => ({ id: n.id, name: n.name, path: pathOf(n), trashed: n.trashedAt !== null })),
      files: () => structuredClone(state.files),
      /** An edit that arrived from another device. */
      remoteEdit(ref: string, body: string | ((body: string) => string)) {
        const n = find(state.notes, ref);
        const tree = setBody(n, typeof body === "string" ? body : body(n.body));
        changed(tree ? [n.notebookId] : [], [n.id]);
      },
      /** Attachment whose content is still on the way. */
      pending(ref: string, on = true) {
        const f = find(state.files, ref);
        if (on) pending.add(f.contentId);
        else pending.delete(f.contentId);
        changed([f.notebookId]);
      },
      /** Makes every save fail, until called with `null`. */
      failSaves: (code: ErrorCode | null) => void (failure = code),
    },
  };
}
