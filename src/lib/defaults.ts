import type { AuthConfig } from "@/ipc/bindings/AuthConfig";
import type { Credential } from "@/ipc/bindings/Credential";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { DesktopProtocol } from "@/ipc/bindings/DesktopProtocol";
import type { Forward } from "@/ipc/bindings/Forward";
import type { Group } from "@/ipc/bindings/Group";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import type { Host } from "@/ipc/bindings/Host";
import type { Identity } from "@/ipc/bindings/Identity";
import type { Preferences } from "@/ipc/bindings/Preferences";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";
import type { Snippet } from "@/ipc/bindings/Snippet";
import type { TerminalConnection } from "@/ipc/bindings/TerminalConnection";
import type { TerminalProfile } from "@/ipc/bindings/TerminalProfile";

export const newAuth = (): AuthConfig => ({
  methods: ["agent", "privateKey", "password", "keyboardInteractive"],
  passwordSecretId: null,
  keySecretId: null,
  keyPath: null,
  passphraseSecretId: null,
});
export const newHost = (): Host => ({
  id: "",
  name: "",
  protocol: "ssh",
  address: "",
  port: 22,
  groupId: null,
  sort: 0,
  tags: [],
  color: null,
  favorite: false,
  environment: "none",
  identityId: null,
  username: "",
  auth: newAuth(),
  jumpHostIds: [],
  keepaliveSecs: 30,
  autoReconnect: true,
  startupCommand: null,
  notes: "",
  os: null,
  x11: false,
});
export const newGroup = (scope: GroupScope = "host", parentId: string | null = null): Group => ({
  id: "",
  name: "",
  scope,
  parentId,
  color: null,
  sort: 0,
});
export const newIdentity = (): Identity => ({ id: "", name: "", username: "", auth: newAuth() });
export const DEFAULT_PORT: Record<DbDriver, number> = { mysql: 3306, postgres: 5432, sqlite: 0, sqlserver: 1433, oracle: 1521, clickhouse: 8123, mongodb: 27017, redis: 6379 };
export const newDb = (): DbConnection => ({
  id: "",
  name: "",
  driver: "postgres",
  hostId: null,
  groupId: null,
  sort: 0,
  address: "localhost",
  port: 5432,
  username: "",
  passwordSecretId: null,
  database: null,
  filePath: null,
  tls: "preferred",
  caCertPath: null,
  readOnly: false,
  environment: "none",
  color: null,
  favorite: false,
  tags: [],
});
export const DESKTOP_PORT: Record<DesktopProtocol, number> = { vnc: 5900, rdp: 3389 };
export const newDesktop = (): RemoteDesktop => ({
  id: "",
  name: "",
  protocol: "rdp",
  hostId: null,
  groupId: null,
  sort: 0,
  address: "",
  port: 3389,
  username: "",
  domain: "",
  passwordSecretId: null,
  viewOnly: false,
  clipboard: true,
  audio: false,
  environment: "none",
  color: null,
  favorite: false,
  tags: [],
});
export const newTerminalConnection = (): TerminalConnection => ({
  id: "",
  name: "",
  kind: "telnet",
  hostId: null,
  groupId: null,
  sort: 0,
  address: "",
  port: 23,
  baudRate: 115_200,
  dataBits: 8,
  stopBits: 1,
  parity: "none",
  flow: "none",
  environment: "none",
  color: null,
  favorite: false,
  tags: [],
});
export const newForward = (): Forward => ({
  id: "",
  name: "",
  hostId: "",
  kind: "local",
  bindAddress: "127.0.0.1",
  bindPort: 0,
  targetAddress: "127.0.0.1",
  targetPort: 80,
  autoStart: false,
});
export const newProfile = (): TerminalProfile => ({ id: "", name: "", shell: "", cwd: null, startupCommand: null, env: {} });
export const newSnippet = (): Snippet => ({ id: "", name: "", body: "", description: "", tags: [], credentials: {} });
export const newCredential = (groupId: string | null = null): Credential => ({
  id: "",
  name: "",
  kind: "token",
  username: "",
  url: "",
  groupId,
  tags: [],
  favorite: false,
  notes: "",
  secretId: null,
  fields: [],
  totpSecretId: null,
  expiresAt: null,
});

/** Values used before the vault opens; the same as the core's. */
export const defaultPreferences = (): Preferences => ({
  locale: "en",
  theme: "system",
  gpuAcceleration: true,
  terminalFontFamily: "JetBrains Mono",
  terminalFontSize: 13,
  terminalTheme: "hostdeck",
  terminalScrollback: 10_000,
  terminalHistory: true,
  terminalProfiles: [],
  terminalDefault: "",
  terminalBlocks: true,
  terminalInput: false,
  terminalNotifySeconds: 30,
  notesFontFamily: "",
  notesFontSize: 14,
  apiHistory: true,
  restoreSession: false,
  verticalTabs: false,
  globalShortcut: "",
  transferParallelism: 3,
  lockAfterMinutes: 15,
  clearClipboardSeconds: 30,
  syncIntervalMinutes: 5,
  externalEditor: null,
  queryPageSize: 500,
  deckMetrics: true,
  checkUpdates: true,
  systemNotifications: true,
  notificationTitles: false,
  boardNoticesOff: [],
  boardBranch: "feature/{key}-{title}",
});

export const TAG_COLORS = ["slate", "blue", "cyan", "green", "olive", "pink", "indigo"] as const;
/** Only palette names become a colour: unknown values (or from future versions) are ignored. */
export const tagColor = (name: string | null) =>
  name && (TAG_COLORS as readonly string[]).includes(name) ? `var(--tag-${name})` : null;
