/* eslint-disable @typescript-eslint/only-throw-error -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiRequestDoc } from "@/ipc/bindings/ApiRequestDoc";
import { Conversation, MAX_MESSAGES } from "@/lib/api/conversation";
import { newApiAuth, newApiRequest, newApiValue } from "@/lib/api/defaults";
import { RequestTab } from "@/lib/api/request-tab";
import { exampleResult } from "@/lib/api/response";
import { MAX_EVENTS, Sending } from "@/lib/api/sending";

type Args = Record<string, unknown>;
let calls: [string, Args][];
let handlers: Record<string, (a: Args) => unknown>;
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const flush = async () => {
  for (let i = 0; i < 12; i++) await Promise.resolve();
};
const later = <T>() => {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((a, b) => ([resolve, reject] = [a, b]));
  return { promise, resolve, reject };
};
/** Sends something through the channel that came with a command. */
const through = (a: Args) => {
  const { id } = a.channel as { id: number };
  let index = 0;
  return (message: unknown) => (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void } }).__TAURI_INTERNALS__.runCallback(id, { index: index++, message });
};
const call: ApiCall = { request: newApiRequest("c"), environmentId: null, hostId: null };
const result = (id: string) => {
  const r = exampleResult({ id: "", status: 200, statusText: "OK", headers: [], body: "x", language: "text" } as never);
  return { ...r, response: { ...r.response!, id } };
};

beforeEach(() => {
  vi.useFakeTimers();
  calls = [];
  handlers = {};
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
});
afterEach(() => {
  vi.useRealTimers();
  clearMocks();
});

describe("a send", () => {
  it("shows the phases and then the result, and frees the body of the previous one", async () => {
    const sending = new Sending();
    const answer = later();
    let say!: (m: unknown) => void;
    handlers.api_send = (a) => ((say = through(a)), answer.promise);
    const done = sending.send(call);
    await flush();
    say({ type: "phase", phase: "tls" });
    say({ type: "progress", received: 5, total: 10 });
    expect(sending.state).toMatchObject({ running: true, phase: "tls", received: 5, total: 10 });
    answer.resolve(result("one"));
    await done;
    expect(sending.state).toMatchObject({ running: false, result: { response: { id: "one" } } });
    handlers.api_send = () => result("two");
    await sending.send(call);
    expect(sent("api_response_close")).toEqual([{ responseId: "one" }]);
  });
  it("cancelling asks the core and shows no result", async () => {
    const sending = new Sending();
    const answer = later();
    handlers.api_send = () => answer.promise;
    const done = sending.send(call);
    void sending.cancel();
    void sending.cancel();
    await flush();
    expect(sent("op_cancel")).toEqual([{ opId: sent("api_send")[0].opId }]);
    answer.reject({ code: "cancelled", message: "", detail: null });
    await done;
    expect(sending.state).toMatchObject({ running: false, cancelling: false, result: null, error: { code: "cancelled" } });
  });
  it("an answer that arrives after closing is not shown and its body is freed", async () => {
    const sending = new Sending();
    const answer = later();
    handlers.api_send = () => answer.promise;
    const done = sending.send(call);
    await flush();
    sending.clear();
    answer.resolve(result("late"));
    await done;
    expect(sending.state.result).toBeNull();
    expect(sent("op_cancel")).toHaveLength(1);
    expect(sent("api_response_close")).toEqual([{ responseId: "late" }]);
  });
  it("two in a row send only once", async () => {
    const sending = new Sending();
    handlers.api_send = () => result("a");
    await Promise.all([sending.send(call), sending.send(call)]);
    expect(sent("api_send")).toHaveLength(1);
  });
  it("a long stream keeps only the last events", async () => {
    const sending = new Sending();
    handlers.api_send = (a) => {
      const say = through(a);
      for (let i = 0; i < MAX_EVENTS + 5; i++) say({ type: "event", event: { at: 0, id: null, event: "message", data: String(i) } });
      return result("s");
    };
    await sending.send(call);
    expect(sending.state.events).toHaveLength(MAX_EVENTS);
    expect(sending.state.events[0].data).toBe("5");
    expect(sending.state.dropped).toBe(5);
  });
});

describe("a conversation", () => {
  const message = (data: string) => ({ type: "message", message: { at: 0, sent: false, data, binary: false, size: 1 } });
  it("opens, receives, sends and closes", async () => {
    const talk = new Conversation();
    let say!: (m: unknown) => void;
    handlers.api_stream_open = (a) => ((say = through(a)), "s1");
    await talk.open(call);
    expect(talk.state.phase).toBe("open");
    say(message("hi"));
    await talk.send("yo");
    expect(sent("api_stream_send")).toEqual([{ streamId: "s1", data: "yo", binary: false }]);
    expect(talk.state.messages.map((m) => m.no)).toEqual([1]);
    say({ type: "closed", code: 1000, reason: "bye", headers: [] });
    expect(talk.state).toMatchObject({ phase: "closed", closed: { code: 1000 } });
    await talk.send("late");
    expect(sent("api_stream_send")).toHaveLength(1);
  });
  it("closing the tab while it opens closes what the core opened", async () => {
    const talk = new Conversation();
    const answer = later<string>();
    handlers.api_stream_open = () => answer.promise;
    const opening = talk.open(call);
    await flush();
    talk.clear();
    answer.resolve("s2");
    await opening;
    await flush();
    expect(sent("op_cancel")).toHaveLength(1);
    expect(sent("api_stream_close")).toEqual([{ streamId: "s2", finish: false }]);
    expect(talk.state.phase).toBe("idle");
  });
  it("everything may end before the answer of the command", async () => {
    const talk = new Conversation();
    handlers.api_stream_open = (a) => {
      const say = through(a);
      say({ type: "open", response: result("r").response });
      say({ type: "closed", code: 0, reason: "", headers: [] });
      return "s3";
    };
    await talk.open(call);
    expect(talk.state.phase).toBe("closed");
  });
  it("keeps only the last messages", async () => {
    const talk = new Conversation();
    let say!: (m: unknown) => void;
    handlers.api_stream_open = (a) => ((say = through(a)), "s4");
    await talk.open(call);
    for (let i = 0; i < MAX_MESSAGES + 3; i++) say(message(String(i)));
    expect(talk.state.messages).toHaveLength(MAX_MESSAGES);
    expect(talk.state).toMatchObject({ dropped: 3, messages: { 0: { no: 4 } } });
  });
});

describe("a request in a tab", () => {
  /** A core with one request and revisions. */
  let core: { request: ApiRequest; revision: number; draft: ApiRequest | null };
  const json = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T;
  const doc = (): ApiRequestDoc => json({ request: core.request, revision: String(core.revision), draft: core.draft });
  const elsewhere = (patch: Partial<ApiRequest>) => Object.assign(core, { request: { ...core.request, ...patch }, revision: core.revision + 1 });
  beforeEach(() => {
    core = { request: { ...newApiRequest("c", "f"), id: "r", name: "R", url: "a" }, revision: 1, draft: null };
    handlers = {
      api_request_get: () => doc(),
      api_request_save: ({ value, revision }) => {
        if (revision !== null && revision !== String(core.revision) && core.request.id === (value as ApiRequest).id) throw { code: "conflict", message: "", detail: null };
        elsewhere({ ...json(value as ApiRequest), id: (value as ApiRequest).id || "made" });
        core.draft = null;
        return doc();
      },
      api_draft_set: ({ draft }) => void (core.draft = json(draft as ApiRequest | null)),
    };
  });
  const opened = async (draft?: ApiRequest) => {
    const tab = new RequestTab("c", "r");
    await tab.load(draft);
    return tab;
  };

  it("opening is not an edit and writes nothing", async () => {
    const tab = await opened();
    await vi.advanceTimersByTimeAsync(5000);
    expect(tab.dirty.value).toBe(false);
    expect(sent("api_draft_set")).toEqual([]);
  });
  it("typing keeps one draft after a pause; going back to the saved form drops it", async () => {
    const tab = await opened();
    for (const url of ["ab", "abc", "abcd"]) {
      tab.state.request.url = url;
      await vi.advanceTimersByTimeAsync(100);
    }
    expect(core.draft).toBeNull();
    await vi.advanceTimersByTimeAsync(1000);
    expect(sent("api_draft_set")).toHaveLength(1);
    expect(core.draft?.url).toBe("abcd");
    tab.state.request.url = "a";
    await vi.advanceTimersByTimeAsync(1000);
    expect(core.draft).toBeNull();
    expect(tab.dirty.value).toBe(false);
  });
  it("comes back with the draft of the last time", async () => {
    core.draft = { ...core.request, url: "drafted" };
    const tab = await opened();
    expect(tab.state.request.url).toBe("drafted");
    expect(tab.dirty.value).toBe(true);
    await tab.discard();
    expect(tab.state.request.url).toBe("a");
    expect(core.draft).toBeNull();
  });
  it("closing right after typing still keeps the draft", async () => {
    const tab = await opened();
    tab.state.request.url = "quick";
    tab.dispose();
    await flush();
    expect(core.draft?.url).toBe("quick");
  });
  it("saving sends the revision it knows and leaves it clean", async () => {
    const tab = await opened();
    tab.state.request.url = "b";
    expect(await tab.save()).toBe(true);
    expect(sent("api_request_save")[0].revision).toBe("1");
    expect(tab.dirty.value).toBe(false);
    await vi.advanceTimersByTimeAsync(2000);
    expect(sent("api_draft_set")).toEqual([]);
  });
  it("what is typed during the save stays as an edit", async () => {
    const tab = await opened();
    const save = handlers.api_request_save;
    const gate = later();
    handlers.api_request_save = async (a) => (await gate.promise, save(a));
    tab.state.request.url = "b";
    const saving = tab.save();
    await flush();
    tab.state.request.url = "bc";
    gate.resolve(null);
    await saving;
    expect(tab.state.request.url).toBe("bc");
    expect(tab.dirty.value).toBe(true);
    await vi.advanceTimersByTimeAsync(1000);
    expect(core.draft?.url).toBe("bc");
  });
  it("the secret kept by the core replaces the typed one even when something else was typed meanwhile", async () => {
    const tab = await opened();
    tab.state.request.auth = { ...newApiAuth("bearer"), params: { token: newApiValue("typed") } };
    const save = handlers.api_request_save;
    const gate = later();
    handlers.api_request_save = async (a) => {
      await gate.promise;
      const d = save(a) as ApiRequestDoc;
      core.request.auth.params.token = d.request.auth.params.token = { ...newApiValue(""), secretId: "s-1" };
      return d;
    };
    const saving = tab.save();
    await flush();
    tab.state.request.url = "other";
    gate.resolve(null);
    await saving;
    expect(tab.state.request.auth.params.token).toMatchObject({ value: "", secretId: "s-1" });
  });
  it("a change made elsewhere shows at once when there is nothing to lose", async () => {
    const tab = await opened();
    elsewhere({ url: "z", name: "New name" });
    await tab.refresh();
    expect(tab.state.request).toMatchObject({ url: "z", name: "New name" });
    expect(tab.dirty.value).toBe(false);
  });
  it("different fields changed on both sides are joined", async () => {
    const tab = await opened();
    tab.state.request.url = "mine";
    elsewhere({ method: "PUT" });
    await tab.refresh();
    expect(tab.state.conflict).toBeNull();
    expect(tab.state.request).toMatchObject({ url: "mine", method: "PUT" });
    await tab.save();
    expect(core.request).toMatchObject({ url: "mine", method: "PUT" });
  });
  it("saving over an unseen change joins it too, without asking", async () => {
    const tab = await opened();
    tab.state.request.url = "mine";
    elsewhere({ name: "Theirs" });
    expect(await tab.save()).toBe(true);
    expect(core.request).toMatchObject({ url: "mine", name: "Theirs" });
  });
  it("the same field on both sides waits for a choice and overwrites nothing", async () => {
    const tab = await opened();
    tab.state.request.url = "mine";
    elsewhere({ url: "theirs" });
    expect(await tab.save()).toBe(false);
    expect(core.request.url).toBe("theirs");
    expect(tab.state.conflict?.request.url).toBe("theirs");
    expect(tab.state.request.url).toBe("mine");
    expect(await tab.save(true)).toBe(true);
    expect(core.request.url).toBe("mine");
    expect(tab.state.conflict).toBeNull();
  });
  it("taking the other version drops the edits and the draft", async () => {
    const tab = await opened();
    tab.state.request.url = "mine";
    await tab.flush();
    elsewhere({ url: "theirs" });
    await tab.refresh();
    await tab.takeOther();
    expect(tab.state.request.url).toBe("theirs");
    expect(tab.dirty.value).toBe(false);
    expect(core.draft).toBeNull();
  });
  it("moving it in the tree is neither an edit nor a conflict", async () => {
    const tab = await opened();
    tab.state.request.url = "mine";
    core.request.folderId = "g";
    await tab.refresh();
    expect(tab.state.request.folderId).toBe("g");
    expect(tab.state.conflict).toBeNull();
  });
  it("deleted elsewhere: what is on the screen can be saved as a new one", async () => {
    const tab = await opened();
    tab.state.request.url = "mine";
    handlers.api_request_get = () => {
      throw { code: "notFound", message: "", detail: null };
    };
    await tab.refresh();
    expect(tab.state.requestId).toBeNull();
    expect(tab.dirty.value).toBe(true);
    await tab.save();
    expect(sent("api_request_save")[0]).toMatchObject({ value: { id: "", url: "mine" }, revision: null });
    expect(tab.state.requestId).toBe("made");
  });
  it("an error while loading can be tried again", async () => {
    handlers.api_request_get = () => {
      throw { code: "io", message: "disk", detail: null };
    };
    const tab = await opened();
    expect(tab.state).toMatchObject({ loading: false, error: { code: "io" } });
    handlers.api_request_get = () => doc();
    await tab.load();
    expect(tab.state.error).toBeNull();
    expect(tab.state.request.url).toBe("a");
  });
  it("a new tab is blank until something is written in it", () => {
    const tab = new RequestTab("c", null);
    expect(tab.blank).toBe(true);
    tab.state.request.url = "https://x.dev/users";
    expect([tab.blank, tab.dirty.value, tab.title]).toEqual([false, true, "/users"]);
  });
});
