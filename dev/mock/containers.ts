/** Docker and Podman of the simulator: this computer, a WSL distribution that is off and a production host. */
import type { ContainerAction } from "@/ipc/bindings/ContainerAction";
import type { ContainerDetail } from "@/ipc/bindings/ContainerDetail";
import type { ContainerEngineInfo } from "@/ipc/bindings/ContainerEngineInfo";
import type { ContainerEvent } from "@/ipc/bindings/ContainerEvent";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerLogLine } from "@/ipc/bindings/ContainerLogLine";
import type { ContainerOutcome } from "@/ipc/bindings/ContainerOutcome";
import type { ContainerPort } from "@/ipc/bindings/ContainerPort";
import type { ContainerResourceKind } from "@/ipc/bindings/ContainerResourceKind";
import type { ContainerResources } from "@/ipc/bindings/ContainerResources";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import { sourceKey } from "@/lib/containers/engine";

interface Context {
  params: URLSearchParams;
  emit: (event: string, payload: unknown) => void;
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
  wait: (ms: number) => Promise<unknown>;
  sender: <T>(channel: { id: number }) => (message: T) => void;
  connect: (hostId: string) => Promise<void>;
  isCancelled: (opId: string) => boolean;
  production: (hostId: string) => boolean;
}
interface Engine {
  items: ContainerItem[];
  resources: ContainerResources;
  watchers: Set<(e: ContainerEvent) => void>;
  logs: Map<string, ContainerLogLine[]>;
}

const HOUR = 3_600_000;
const DAY = 24 * HOUR;
const MB = 1024 * 1024;
const start = Date.now();
/** The same id for the same name, long as the real ones. */
const idOf = (name: string) => {
  let n = 7;
  for (const ch of name) n = (n * 31 + ch.charCodeAt(0)) >>> 0;
  return Array.from({ length: 64 }, (_, i) => ((n = (n * 1_103_515_245 + 12_345 + i) >>> 0) >>> 16 & 15).toString(16)).join("");
};
const open = (publicPort: number, privatePort: number): ContainerPort[] => ["0.0.0.0", "::"].map((address) => ({ address, publicPort, privatePort, protocol: "tcp" }));
const inner = (privatePort: number): ContainerPort => ({ address: null, publicPort: null, privatePort, protocol: "tcp" });
const container = (project: string | null, service: string, image: string, patch: Partial<ContainerItem> = {}): ContainerItem => {
  const name = project ? `${project}-${service}-1` : service;
  return { id: idOf(name), name, image, state: "running", health: null, status: "Up 3 hours", createdAt: start - 2 * DAY, ports: [], project, service: project && service, ...patch };
};
const stopped = (code: number, ago: string): Partial<ContainerItem> => ({ state: "exited", status: `Exited (${code}) ${ago} ago` });

const LOCAL = (): ContainerItem[] => [
  container("shop", "web", "nginx:1.29-alpine", { ports: [...open(8080, 80), inner(443)], health: "healthy", status: "Up 3 hours (healthy)" }),
  container("shop", "api", "shop/api:2.14.0", { ports: open(3000, 3000), health: "healthy", status: "Up 3 hours (healthy)" }),
  container("shop", "worker", "shop/api:2.14.0", { health: "unhealthy", status: "Up 3 hours (unhealthy)" }),
  container("shop", "db", "postgres:17-alpine", { ports: [{ address: "127.0.0.1", publicPort: 5432, privatePort: 5432, protocol: "tcp" }], health: "healthy" }),
  container("shop", "cache", "redis:8-alpine", { ports: [inner(6379)] }),
  container("shop", "migrate", "shop/api:2.14.0", stopped(0, "3 hours")),
  container("metrics", "prometheus", "prom/prometheus:v3.7.0", { ports: open(9090, 9090) }),
  container("metrics", "grafana", "grafana/grafana:12.3.0", { ports: open(3001, 3000) }),
  container("metrics", "exporter", "prom/node-exporter:v1.10.2", { state: "restarting", status: "Restarting (1) 12 seconds ago", ports: [inner(9100)] }),
  container(null, "mailpit", "axllent/mailpit:v1.27", { ports: [...open(8025, 8025), ...open(1025, 1025)] }),
  container(null, "old-registry", "registry:2", stopped(137, "5 weeks")),
];
const WSL = (): ContainerItem[] => [container("sandbox", "app", "node:24-slim", { ports: open(5173, 5173) }), container("sandbox", "queue", "rabbitmq:4-management", { ports: [...open(15672, 15672), inner(5672)] })];
const HOST = (): ContainerItem[] => [
  container("storefront", "proxy", "docker.io/library/caddy:2.10", { ports: [...open(80, 80), ...open(443, 443)], status: "Up 12 days" }),
  container("storefront", "app", "registry.example.com/storefront:2026.12.3", { ports: [inner(8000)], health: "healthy", status: "Up 12 days (healthy)" }),
  container("storefront", "jobs", "registry.example.com/storefront:2026.12.3", { status: "Up 12 days" }),
  container(null, "backup", "docker.io/restic/restic:0.18.1", stopped(0, "9 hours")),
];

const image = (tag: string | null, size: number, days: number, inUse = true) => ({ id: `sha256:${idOf(`image ${tag ?? days}`)}`, tags: tag ? [tag] : [], size: size * MB, createdAt: start - days * DAY, inUse });
const resourcesOf = (items: ContainerItem[], extra: boolean): ContainerResources => ({
  images: [
    ...[...new Set(items.map((c) => c.image))].map((tag, i) => image(tag, [52, 418, 276, 41, 310, 488, 26, 32, 25][i % 9], 4 + i * 6)),
    ...(extra ? [image("shop/api:2.13.2", 415, 31, false), image("node:22-slim", 228, 74, false), image(null, 409, 12, false), image(null, 407, 19, false)] : []),
  ],
  volumes: [
    { name: "shop_db-data", driver: "local", createdAt: start - 96 * DAY, project: "shop", inUse: true },
    { name: "metrics_grafana", driver: "local", createdAt: start - 40 * DAY, project: "metrics", inUse: true },
    ...(extra ? [{ name: "old-shop_db-data", driver: "local", createdAt: start - 410 * DAY, project: "old-shop", inUse: false }, { name: idOf("anonymous"), driver: "local", createdAt: start - 55 * DAY, project: null, inUse: false }] : []),
  ],
  networks: [
    ...["bridge", "host", "none"].map((name) => ({ id: idOf(`network ${name}`), name, driver: name === "none" ? "null" : name, project: null, inUse: name === "bridge", builtIn: true })),
    { id: idOf("network shop"), name: "shop_default", driver: "bridge", project: "shop", inUse: true, builtIn: false },
    ...(extra ? [{ id: idOf("network old"), name: "old-shop_default", driver: "bridge", project: "old-shop", inUse: false, builtIn: false }] : []),
  ],
});

const LINES: Record<string, [ContainerLogLine["stream"], string][]> = {
  web: [["stdout", '172.18.0.1 - - "GET / HTTP/1.1" 200 4821 "-" "Mozilla/5.0"'], ["stdout", '172.18.0.1 - - "GET /api/products?page=2 HTTP/1.1" 200 18344'], ["stderr", "[warn] 29#29: *412 an upstream response is buffered to a temporary file /var/cache/nginx/proxy_temp/3/01"], ["stdout", '172.18.0.1 - - "POST /api/orders HTTP/1.1" 201 312']],
  api: [["stdout", "\x1b[32mINFO\x1b[0m  GET /products 200 in 14 ms"], ["stdout", "\x1b[32mINFO\x1b[0m  POST /orders 201 in 48 ms order=18421"], ["stderr", "\x1b[33mWARN\x1b[0m  slow query (812 ms): select * from orders where customer_id = $1"], ["stdout", "\x1b[32mINFO\x1b[0m  cache hit key=products:page:2"], ["stderr", "\x1b[31mERROR\x1b[0m payment gateway timed out after 5000 ms, retrying (1/3)"]],
  db: [["stderr", "LOG:  checkpoint starting: time"], ["stderr", "LOG:  checkpoint complete: wrote 214 buffers (1.3%); 0 WAL file(s) added, 0 removed, 1 recycled"]],
};
const linesOf = (c: ContainerItem) => LINES[c.service ?? ""] ?? [["stdout", `${c.name}: ready`], ["stdout", "heartbeat ok"], ["stdout", '{"level":"info","msg":"<b>not markup</b>","jobs":3}']];

const ENV: Record<string, string> = { DATABASE_URL: "postgres://shop:example-password@db:5432/shop", LOG_LEVEL: "info", NODE_ENV: "production", PATH: "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin", PAYMENT_TOKEN: "example-token", SENTRY_DSN: "" };

export function containersMock({ params, emit, fail, wait, sender, connect, isCancelled, production }: Context) {
  const mode = params.get("containers") ?? (params.has("empty") ? "none" : "");
  const LOCAL_SOURCE: ContainerSource = { place: { type: "local" }, engine: "docker" };
  const WSL_SOURCE: ContainerSource = { place: { type: "wsl", distro: "Ubuntu-24.04" }, engine: "docker" };
  const HOST_SOURCE: ContainerSource = { place: { type: "host", hostId: "h-web1" }, engine: "podman" };
  const found: ContainerEngineInfo[] =
    mode === "none"
      ? []
      : [
          { source: LOCAL_SOURCE, state: mode === "stopped" || mode === "denied" ? mode : "ready", version: "29.1.3" },
          ...(mode === "stopped" || mode === "denied" ? [] : [{ source: WSL_SOURCE, state: "asleep", version: null } as const, { source: HOST_SOURCE, state: "ready", version: "5.7.1" } as const]),
        ];
  const many = Array.from({ length: 200 }, (_, i) => container(i % 20 < 14 ? `project-${Math.floor(i / 20) + 1}` : null, `service-${i + 1}`, "alpine:3.23", i % 7 ? { ports: open(20_000 + i, 80) } : stopped(0, "2 days")));
  const engine = (items: ContainerItem[], extra = false): Engine => ({ items, resources: resourcesOf(items, extra), watchers: new Set(), logs: new Map() });
  const engines = new Map([
    [sourceKey(LOCAL_SOURCE), engine(mode === "many" ? many : LOCAL(), true)],
    [sourceKey(WSL_SOURCE), engine(WSL())],
    [sourceKey(HOST_SOURCE), engine(HOST())],
  ]);
  const at = (source: ContainerSource) => engines.get(sourceKey(source)) ?? fail("notFound", "no such engine");
  const find = (source: ContainerSource, id: string) => at(source).items.find((c) => c.id === id) ?? fail("notFound", `No such container: ${id.slice(0, 12)}`);
  const setState = (source: ContainerSource, state: ContainerEngineInfo["state"]) => {
    const info = found.find((e) => sourceKey(e.source) === sourceKey(source));
    if (!info || info.state === state) return;
    info.state = state;
    emit("containers:engines", structuredClone(found));
  };
  const reach = async (source: ContainerSource) => {
    const info = found.find((e) => sourceKey(e.source) === sourceKey(source)) ?? fail("notFound");
    if (source.place.type === "host") await connect(source.place.hostId);
    if (info.state === "stopped") fail("network", "connect: no such file or directory");
    if (info.state === "denied") fail("permissionDenied", "connect: permission denied");
    if (info.state === "asleep") {
      await wait(900);
      setState(source, "ready");
    }
  };
  const list = (e: Engine) => {
    for (const send of e.watchers) send({ type: "list", containers: structuredClone(e.items) });
  };
  const changed = (e: Engine) => {
    for (const send of e.watchers) send({ type: "resources" });
  };
  const running = (c: ContainerItem) => c.state === "running";

  const logOf = (e: Engine, c: ContainerItem) => {
    let log = e.logs.get(c.id);
    if (!log) {
      const lines = linesOf(c);
      e.logs.set(c.id, (log = Array.from({ length: 640 }, (_, i): ContainerLogLine => {
        const [stream, text] = lines[i % lines.length];
        return { stream, time: Date.now() - (640 - i) * 1700, text };
      })));
    }
    return log;
  };
  let tick = 0;
  const wave = (seed: string, spread: number) => ((seed.charCodeAt(3) * 7 + seed.charCodeAt(9)) % 40) / 40 * spread + Math.abs(Math.sin(tick / 3 + seed.charCodeAt(5))) * spread * 0.3;
  const stats = (e: Engine): ContainerEvent => ({ type: "stats", stats: e.items.filter(running).map((c) => ({ id: c.id, cpuPercent: tick ? wave(c.id, 9) : null, memoryBytes: Math.round((24 + wave(c.id, 380)) * MB), memoryLimit: c.service === "db" ? 1024 * MB : null })) });

  const change: Record<Exclude<ContainerAction["type"], "remove">, (c: ContainerItem) => void> = {
    start: (c) => Object.assign(c, { state: "running", status: "Up 1 second" }),
    stop: (c) => Object.assign(c, { state: "exited", health: null, status: "Exited (0) 1 second ago" }),
    restart: (c) => Object.assign(c, { state: "running", status: "Up 1 second" }),
  };

  // The type of each command is in `src/ipc/commands.ts`.
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const commands: Record<string, (a: any) => unknown> = {
    container_engines: async (a: { refresh: boolean }) => (a.refresh && (await wait(250)), structuredClone(found)),
    container_watch: async (a: { source: ContainerSource; opId: string; channel: { id: number } }) => {
      const send = sender<ContainerEvent>(a.channel);
      await reach(a.source);
      const e = at(a.source);
      await wait(120);
      send({ type: "list", containers: structuredClone(e.items) });
      e.watchers.add(send);
      const since = Date.now();
      let last = 0;
      try {
        while (!isCancelled(a.opId)) {
          if (dropped.delete(sourceKey(a.source))) fail("network", "connection reset");
          if (Date.now() - last > (last ? 3000 : 0)) {
            last = Date.now();
            send(stats(e));
            if (last - since > 100) tick++;
            tick ||= 1;
          }
          await wait(100);
        }
      } finally {
        e.watchers.delete(send);
      }
      fail("cancelled");
    },
    container_action: async (a: { source: ContainerSource; ids: string[]; action: ContainerAction; confirmed: boolean }): Promise<ContainerOutcome[]> => {
      const { type } = a.action;
      const guarded = type === "remove" || (type !== "start" && a.source.place.type === "host" && production(a.source.place.hostId));
      if (guarded && !a.confirmed) fail("confirmationRequired");
      const e = at(a.source);
      await wait(500);
      const outcomes = a.ids.map((id): ContainerOutcome => {
        const c = e.items.find((x) => x.id === id);
        if (!c) return { id, error: { code: "notFound", message: `No such container: ${id.slice(0, 12)}`, detail: null } };
        if (type === "start" && c.name === "old-registry") return { id, error: { code: "conflict", message: "Bind for 0.0.0.0:5000 failed: port is already allocated", detail: null } };
        if (type === "remove") e.items = e.items.filter((x) => x !== c);
        else {
          change[type](c);
          const boot = type === "stop" ? "shutting down" : "started";
          logOf(e, c).push({ stream: "stdout", time: Date.now(), text: `${c.service ?? c.name}: ${boot}` });
        }
        return { id, error: null };
      });
      list(e);
      if (type === "remove") changed(e);
      return outcomes;
    },
    container_inspect: async (a: { source: ContainerSource; id: string }): Promise<ContainerDetail> => {
      await wait(90);
      const c = find(a.source, a.id);
      const db = c.image.includes("postgres");
      return {
        id: c.id, name: c.name, image: c.image,
        command: db ? ["docker-entrypoint.sh", "postgres"] : ["node", "server.js", "--greeting", "hello world"],
        createdAt: c.createdAt, startedAt: c.createdAt + HOUR, finishedAt: running(c) ? null : start - HOUR, exitCode: running(c) ? null : Number(/\((\d+)\)/.exec(c.status)?.[1] ?? 0),
        restartPolicy: c.project ? "unless-stopped" : "no", restartCount: c.state === "restarting" ? 14 : 0,
        env: Object.keys(ENV),
        mounts: db ? [{ kind: "volume", source: "shop_db-data", target: "/var/lib/postgresql/data", readOnly: false }] : [{ kind: "bind", source: "/home/alex/shop/config", target: "/etc/app", readOnly: true }, { kind: "tmpfs", source: "", target: "/tmp", readOnly: false }],
        networks: [{ network: c.project ? `${c.project}_default` : "bridge", ipAddress: running(c) ? "172.18.0.4" : null }],
      };
    },
    container_env: async (a: { source: ContainerSource; id: string; name: string }) => (await wait(60), find(a.source, a.id), ENV[a.name] ?? fail("notFound")),
    container_logs: async (a: { source: ContainerSource; id: string; tail: number; opId: string; channel: { id: number } }) => {
      const send = sender<ContainerLogLine[]>(a.channel);
      const e = at(a.source);
      const c = find(a.source, a.id);
      const log = logOf(e, c);
      await wait(60);
      let sent = Math.max(0, log.length - a.tail);
      const lines = linesOf(c);
      let n = 0;
      let next = Date.now() + 700;
      for (;;) {
        if (isCancelled(a.opId)) fail("cancelled");
        const now = e.items.find((x) => x.id === a.id);
        if (now && running(now) && Date.now() > next) {
          next = Date.now() + 700;
          const [stream, text] = lines[n++ % lines.length];
          log.push({ stream, time: Date.now(), text });
        }
        if (log.length > sent) send(log.slice(sent));
        sent = log.length;
        if (!now || !running(now)) return;
        await wait(60);
      }
    },
    container_resources: async (a: { source: ContainerSource }) => (await wait(150), structuredClone(at(a.source).resources)),
    container_resource_remove: async (a: { source: ContainerSource; kind: ContainerResourceKind; ids: string[] }): Promise<ContainerOutcome[]> => {
      const e = at(a.source);
      await wait(400);
      const r = e.resources;
      const outcomes = a.ids.map((id): ContainerOutcome => {
        const row = a.kind === "image" ? r.images.find((x) => x.id === id) : a.kind === "volume" ? r.volumes.find((x) => x.name === id) : r.networks.find((x) => x.id === id);
        if (!row || row.inUse) return { id, error: { code: row ? "conflict" : "notFound", message: row ? "in use by a container" : "not found", detail: null } };
        r.images = r.images.filter((x) => x !== row);
        r.volumes = r.volumes.filter((x) => x !== row);
        r.networks = r.networks.filter((x) => x !== row);
        return { id, error: null };
      });
      changed(e);
      return outcomes;
    },
  };
  /** Engines whose connection drops at the next turn. */
  const dropped = new Set<string>();
  const byPlace = { local: LOCAL_SOURCE, wsl: WSL_SOURCE, host: HOST_SOURCE };
  return {
    commands,
    /** Opening a terminal reaches the engine, and needs the container running. */
    enter: async (source: ContainerSource, id: string) => {
      await reach(source);
      if (!running(find(source, id))) fail("conflict", "container is not running");
    },
    control: {
      state: (place: keyof typeof byPlace, state: ContainerEngineInfo["state"]) => setState(byPlace[place], state),
      drop: (place: keyof typeof byPlace) => void dropped.add(sourceKey(byPlace[place])),
      none: () => emit("containers:engines", []),
      flood: (name: string, lines: number) => {
        const e = at(LOCAL_SOURCE);
        const log = logOf(e, e.items.find((c) => c.name === name)!);
        for (let i = 0; i < lines; i++) log.push({ stream: "stdout", time: Date.now(), text: `flood ${i} ${"abcdefghij".repeat(i % 30)}` });
      },
    },
  };
}
