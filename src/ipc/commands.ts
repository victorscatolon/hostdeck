/**
 * Contract between the UI and the core. Each function corresponds to a Tauri command with the same
 * name in snake_case and the same arguments. Errors arrive as `AppError`.
 */
import { Channel } from "@tauri-apps/api/core";
import { invoke } from "./invoke";
import type { BoardInbox } from "@/ipc/bindings/BoardInbox";
import type { BranchStart } from "@/ipc/bindings/BranchStart";
import type { FoundCard } from "@/ipc/bindings/FoundCard";
import type { InboxMark } from "@/ipc/bindings/InboxMark";
import type { JsonValue } from "@/ipc/bindings/serde_json/JsonValue";
import type { OpenedTerminal } from "@/ipc/bindings/OpenedTerminal";
import type { LocalShell } from "@/ipc/bindings/LocalShell";
import type { Completion } from "@/ipc/bindings/Completion";
import type { AllCapabilities } from "./bindings/AllCapabilities";
import type { CatalogItem } from "./bindings/CatalogItem";
import type { CatalogRequest } from "./bindings/CatalogRequest";
import type { Dashboard } from "./bindings/Dashboard";
import type { ErrorDetail } from "./bindings/ErrorDetail";
import type { HostSummary } from "./bindings/HostSummary";
import type { ObserveSource } from "./bindings/ObserveSource";
import type { QueryRequest } from "./bindings/QueryRequest";
import type { QueryResult } from "./bindings/QueryResult";
import type { SearchResult } from "./bindings/SearchResult";
import type { ServiceLink } from "./bindings/ServiceLink";
import type { ServiceOverview } from "./bindings/ServiceOverview";
import type { SourceInfo } from "./bindings/SourceInfo";
import type { SourceRef } from "./bindings/SourceRef";
import type { TimeRange } from "./bindings/TimeRange";
import type { Trace } from "./bindings/Trace";
import type { Widget } from "./bindings/Widget";
import type { ActiveForward } from "./bindings/ActiveForward";
import type { ApiAuth } from "./bindings/ApiAuth";
import type { ApiBodyText } from "./bindings/ApiBodyText";
import type { ApiCall } from "./bindings/ApiCall";
import type { ApiChanged } from "./bindings/ApiChanged";
import type { ApiCodeTarget } from "./bindings/ApiCodeTarget";
import type { ApiCollection } from "./bindings/ApiCollection";
import type { ApiCookie } from "./bindings/ApiCookie";
import type { ApiEnvironment } from "./bindings/ApiEnvironment";
import type { ApiExample } from "./bindings/ApiExample";
import type { ApiExportOptions } from "./bindings/ApiExportOptions";
import type { ApiExportSummary } from "./bindings/ApiExportSummary";
import type { ApiFolder } from "./bindings/ApiFolder";
import type { ApiGrpcService } from "./bindings/ApiGrpcService";
import type { ApiHistoryEntry } from "./bindings/ApiHistoryEntry";
import type { ApiHistoryItem } from "./bindings/ApiHistoryItem";
import type { ApiImportOptions } from "./bindings/ApiImportOptions";
import type { ApiImportPreview } from "./bindings/ApiImportPreview";
import type { ApiImportSource } from "./bindings/ApiImportSource";
import type { ApiImportSummary } from "./bindings/ApiImportSummary";
import type { ApiItemRef } from "./bindings/ApiItemRef";
import type { ApiLocal } from "./bindings/ApiLocal";
import type { ApiReportFormat } from "./bindings/ApiReportFormat";
import type { ApiRequest } from "./bindings/ApiRequest";
import type { ApiRequestDoc } from "./bindings/ApiRequestDoc";
import type { ApiResult } from "./bindings/ApiResult";
import type { ApiRunEvent } from "./bindings/ApiRunEvent";
import type { ApiRunOptions } from "./bindings/ApiRunOptions";
import type { ApiRunSummary } from "./bindings/ApiRunSummary";
import type { ApiScriptText } from "./bindings/ApiScriptText";
import type { ApiSearchHit } from "./bindings/ApiSearchHit";
import type { ApiSendEvent } from "./bindings/ApiSendEvent";
import type { ApiSpecChange } from "./bindings/ApiSpecChange";
import type { ApiSpecChoice } from "./bindings/ApiSpecChoice";
import type { ApiStreamEvent } from "./bindings/ApiStreamEvent";
import type { ApiTree } from "./bindings/ApiTree";
import type { ApiValue } from "./bindings/ApiValue";
import type { ApiVisibleVariable } from "./bindings/ApiVisibleVariable";
import type { AuthPrompt } from "./bindings/AuthPrompt";
import type { CommandHistoryItem } from "./bindings/CommandHistoryItem";
import type { CompletionTable } from "./bindings/CompletionTable";
import type { ConnectionInfo } from "./bindings/ConnectionInfo";
import type { ContainerAction } from "./bindings/ContainerAction";
import type { ContainerDetail } from "./bindings/ContainerDetail";
import type { ContainerEngineInfo } from "./bindings/ContainerEngineInfo";
import type { ContainerEvent } from "./bindings/ContainerEvent";
import type { ContainerLogLine } from "./bindings/ContainerLogLine";
import type { ContainerOutcome } from "./bindings/ContainerOutcome";
import type { ContainerResourceKind } from "./bindings/ContainerResourceKind";
import type { ContainerResources } from "./bindings/ContainerResources";
import type { ContainerSource } from "./bindings/ContainerSource";
import type { Credential } from "./bindings/Credential";
import type { CsvImport } from "./bindings/CsvImport";
import type { CsvPreview } from "./bindings/CsvPreview";
import type { Danger } from "./bindings/Danger";
import type { DbConnection } from "./bindings/DbConnection";
import type { DbDriver } from "./bindings/DbDriver";
import type { DesktopEvent } from "./bindings/DesktopEvent";
import type { DesktopInput } from "./bindings/DesktopInput";
import type { DbNode } from "./bindings/DbNode";
import type { DirListing } from "./bindings/DirListing";
import type { ExportFormat } from "./bindings/ExportFormat";
import type { FileEntry } from "./bindings/FileEntry";
import type { FileRef } from "./bindings/FileRef";
import type { FileVersion } from "./bindings/FileVersion";
import type { FolderChange } from "./bindings/FolderChange";
import type { FolderOutcome } from "./bindings/FolderOutcome";
import type { Forward } from "./bindings/Forward";
import type { Group } from "./bindings/Group";
import type { Host } from "./bindings/Host";
import type { HostKeyInfo } from "./bindings/HostKeyInfo";
import type { Identity } from "./bindings/Identity";
import type { JobProgress } from "./bindings/JobProgress";
import type { BaseResult } from "./bindings/BaseResult";
import type { Notebook } from "./bindings/Notebook";
import type { NoteAnchors } from "./bindings/NoteAnchors";
import type { NoteDoc } from "./bindings/NoteDoc";
import type { NoteFile } from "./bindings/NoteFile";
import type { NoteFolder } from "./bindings/NoteFolder";
import type { NoteFormat } from "./bindings/NoteFormat";
import type { NoteGraph } from "./bindings/NoteGraph";
import type { NoteGraphOptions } from "./bindings/NoteGraphOptions";
import type { NoteItemRef } from "./bindings/NoteItemRef";
import type { NoteLinks } from "./bindings/NoteLinks";
import type { NoteMatches } from "./bindings/NoteMatches";
import type { NoteMeta } from "./bindings/NoteMeta";
import type { NoteProperty } from "./bindings/NoteProperty";
import type { NoteSaved } from "./bindings/NoteSaved";
import type { McpActivity } from "./bindings/McpActivity";
import type { McpAnswer } from "./bindings/McpAnswer";
import type { McpConfig } from "./bindings/McpConfig";
import type { McpStatus } from "./bindings/McpStatus";
import type { NotesChanged } from "./bindings/NotesChanged";
import type { NotesTree } from "./bindings/NotesTree";
import type { NoteTag } from "./bindings/NoteTag";
import type { NoteTarget } from "./bindings/NoteTarget";
import type { NoteVersion } from "./bindings/NoteVersion";
import type { ObsidianImport } from "./bindings/ObsidianImport";
import type { ObsidianPreview } from "./bindings/ObsidianPreview";
import type { ObsidianReport } from "./bindings/ObsidianReport";
import type { ObsidianVault } from "./bindings/ObsidianVault";
import type { OAuthService } from "./bindings/OAuthService";
import type { OverwritePolicy } from "./bindings/OverwritePolicy";
import type { PasswordOptions } from "./bindings/PasswordOptions";
import type { Preferences } from "./bindings/Preferences";
import type { QueryEvent } from "./bindings/QueryEvent";
import type { QueryHistoryItem } from "./bindings/QueryHistoryItem";
import type { RemoteDesktop } from "./bindings/RemoteDesktop";
import type { RowEdit } from "./bindings/RowEdit";
import type { SavedQuery } from "./bindings/SavedQuery";
import type { SerialPort } from "./bindings/SerialPort";
import type { Snippet } from "./bindings/Snippet";
import type { SnippetCall } from "./bindings/SnippetCall";
import type { ImportPreview } from "./bindings/ImportPreview";
import type { ImportSource } from "./bindings/ImportSource";
import type { ImportSummary } from "./bindings/ImportSummary";
import type { SshConfigEntry } from "./bindings/SshConfigEntry";
import type { SyncConflict } from "./bindings/SyncConflict";
import type { SyncDevice } from "./bindings/SyncDevice";
import type { SyncDirection } from "./bindings/SyncDirection";
import type { SyncProviderConfig } from "./bindings/SyncProviderConfig";
import type { SyncStatus } from "./bindings/SyncStatus";
import type { TableRef } from "./bindings/TableRef";
import type { TerminalConnection } from "./bindings/TerminalConnection";
import type { TerminalEvent } from "./bindings/TerminalEvent";
import type { TerminalSize } from "./bindings/TerminalSize";
import type { TextFile } from "./bindings/TextFile";
import type { Board } from "./bindings/Board";
import type { BoardCapabilities } from "./bindings/BoardCapabilities";
import type { BoardInfo } from "./bindings/BoardInfo";
import type { BoardTool } from "./bindings/BoardTool";
import type { BoardUser } from "./bindings/BoardUser";
import type { Card } from "./bindings/Card";
import type { CardAttachment } from "./bindings/CardAttachment";
import type { CardChange } from "./bindings/CardChange";
import type { CardChild } from "./bindings/CardChild";
import type { CardComment } from "./bindings/CardComment";
import type { CardField } from "./bindings/CardField";
import type { CardLabel } from "./bindings/CardLabel";
import type { CardHistory } from "./bindings/CardHistory";
import type { CardPage } from "./bindings/CardPage";
import type { CardScope } from "./bindings/CardScope";
import type { CardSummary } from "./bindings/CardSummary";
import type { CardTypeInfo } from "./bindings/CardTypeInfo";
import type { Checklist } from "./bindings/Checklist";
import type { ChecklistChange } from "./bindings/ChecklistChange";
import type { CreateResult } from "./bindings/CreateResult";
import type { MovePlan } from "./bindings/MovePlan";
import type { MoveRequest } from "./bindings/MoveRequest";
import type { MoveResult } from "./bindings/MoveResult";
import type { NamedItem } from "./bindings/NamedItem";
import type { NewCard } from "./bindings/NewCard";
import type { BoardAccount } from "./bindings/BoardAccount";
import type { BoardLink } from "./bindings/BoardLink";
import type { TotpCode } from "./bindings/TotpCode";
import type { TransferInfo } from "./bindings/TransferInfo";
import type { TransferRequest } from "./bindings/TransferRequest";
import type { X11Status } from "./bindings/X11Status";
import type { CreatedPull } from "./bindings/CreatedPull";
import type { ForgeBranch } from "./bindings/ForgeBranch";
import type { ForgePerson } from "./bindings/ForgePerson";
import type { ForgeProject } from "./bindings/ForgeProject";
import type { IssueAction } from "./bindings/IssueAction";
import type { IssueDetail } from "./bindings/IssueDetail";
import type { IssueFilter } from "./bindings/IssueFilter";
import type { IssuePage } from "./bindings/IssuePage";
import type { IssueRef } from "./bindings/IssueRef";
import type { NewIssue } from "./bindings/NewIssue";
import type { NewPull } from "./bindings/NewPull";
import type { PipelineSummary } from "./bindings/PipelineSummary";
import type { ProjectDetail } from "./bindings/ProjectDetail";
import type { ForgeAccount } from "./bindings/ForgeAccount";
import type { ForgeCapabilities } from "./bindings/ForgeCapabilities";
import type { ForgeInbox } from "./bindings/ForgeInbox";
import type { ForgeKind } from "./bindings/ForgeKind";
import type { ForgeTest } from "./bindings/ForgeTest";
import type { JobAction } from "./bindings/JobAction";
import type { JobLog } from "./bindings/JobLog";
import type { Pipeline } from "./bindings/Pipeline";
import type { PipelineRef } from "./bindings/PipelineRef";
import type { PullAction } from "./bindings/PullAction";
import type { PullDetail } from "./bindings/PullDetail";
import type { PullDiff } from "./bindings/PullDiff";
import type { PullFilter } from "./bindings/PullFilter";
import type { PullPage } from "./bindings/PullPage";
import type { PullRef } from "./bindings/PullRef";
import type { PullThread } from "./bindings/PullThread";
import type { VaultStatus } from "./bindings/VaultStatus";
import type { Workspace } from "./bindings/Workspace";

/** Entities the UI can edit, by type. */
export interface EntityMap {
  group: Group;
  host: Host;
  identity: Identity;
  dbConnection: DbConnection;
  snippet: Snippet;
  savedQuery: SavedQuery;
  forward: Forward;
  workspace: Workspace;
  credential: Credential;
  observeSource: ObserveSource;
  dashboard: Dashboard;
  widget: Widget;
  serviceLink: ServiceLink;
  remoteDesktop: RemoteDesktop;
  terminalConnection: TerminalConnection;
  boardAccount: BoardAccount;
  boardLink: BoardLink;
  forgeAccount: ForgeAccount;
}
export type EditableKind = keyof EntityMap;

/** Low-volume events (Tauri `listen`). */
export interface AppEvents {
  "vault:changed": VaultStatus;
  /** Change coming from the sync or another part of the core: reload the given type. */
  "entities:changed": { kinds: string[] };
  "ssh:connection": ConnectionInfo;
  "ssh:host-key": { requestId: string; info: HostKeyInfo };
  "ssh:auth-prompt": { requestId: string; prompt: AuthPrompt };
  "forwards:changed": ActiveForward[];
  "sync:status": SyncStatus;
  /** Already in the index. With every field empty, reload everything. */
  "notes:changed": NotesChanged;
  /** Collections or environments changed, here, by the sync or in a linked folder. */
  "api:changed": ApiChanged;
  /** Code to type in the page that opens, during `apiOauth2Token`. */
  "api:device-code": { opId: string; userCode: string; verificationUrl: string; expiresAt: number };
  /** The whole list, whenever an engine appears, goes away or changes state. */
  "containers:engines": ContainerEngineInfo[];
  /** `target` of the notification that was clicked. */
  "notification:opened": string;
  /** The server started or stopped, a change waits for the user, or the core changed the permissions: read again. */
  "mcp:changed": null;
  /** New line of the log, or a new state of one. */
  "mcp:activity": McpActivity;
  /** File open in an external editor: uploaded, or changed on the server in the meantime. */
  "files:external-edit": { file: FileRef; status: "uploaded" | "remoteChanged" | "failed"; message: string | null };
}

function channel<T>(onMessage: (message: T) => void): Channel<T> {
  const c = new Channel<T>();
  c.onmessage = onMessage;
  return c;
}

// Vault
export const vaultStatus = () => invoke<VaultStatus>("vault_status");
/** Returns the recovery kit, shown only once. */
export const vaultCreate = (password: string) => invoke<string>("vault_create", { password });
export const vaultUnlock = (password: string) => invoke<void>("vault_unlock", { password });
export const vaultUnlockKeychain = () => invoke<void>("vault_unlock_keychain");
/** Unlocks with the kit and sets a new password; returns the new kit. */
export const vaultRecover = (kit: string, newPassword: string) =>
  invoke<string>("vault_recover", { kit, newPassword });
export const vaultLock = () => invoke<void>("vault_lock");
export const vaultChangePassword = (current: string, next: string) =>
  invoke<void>("vault_change_password", { current, next });
export const vaultSetKeychain = (enabled: boolean) => invoke<void>("vault_set_keychain", { enabled });
/** Resets the inactivity counter. Call sparingly (at most every 15 s). */
export const vaultTouch = () => invoke<void>("vault_touch");

// Entities
export const entityList = <K extends EditableKind>(kind: K) => invoke<EntityMap[K][]>("entity_list", { kind });
/** An empty id creates. Returns the saved record. */
export const entitySave = <K extends EditableKind>(kind: K, value: EntityMap[K]) =>
  invoke<EntityMap[K]>("entity_save", { kind, value });
export const entityDelete = (kind: EditableKind, id: string) => invoke<void>("entity_delete", { kind, id });
/** Writes a secret and returns the id to keep in the entity. An existing `id` replaces it. */
export const secretSet = (id: string | null, value: string) => invoke<string>("secret_set", { id, value });
/** Only by explicit user action. */
export const secretReveal = (id: string) => invoke<string>("secret_reveal", { id });
/** Copies without going through the UI and clears the clipboard afterwards. */
export const secretCopy = (id: string) => invoke<void>("secret_copy", { id });
export const secretDelete = (id: string) => invoke<void>("secret_delete", { id });
/** Current one-time code. The key never leaves the core. */
export const credentialTotp = (secretId: string) => invoke<TotpCode>("credential_totp", { secretId });
export const credentialTotpCopy = (secretId: string) => invoke<void>("credential_totp_copy", { secretId });
/** Fails with `invalidInput` if it is neither a Base32 key nor an `otpauth://totp` address. */
export const credentialTotpCheck = (value: string) => invoke<void>("credential_totp_check", { value });
export const passwordGenerate = (options: PasswordOptions) => invoke<string>("password_generate", { options });
export const preferencesGet = () => invoke<Preferences>("preferences_get");
export const preferencesSet = (value: Preferences) => invoke<void>("preferences_set", { value });
export const keymapGet = () => invoke<Record<string, string>>("keymap_get");
export const keymapSet = (value: Record<string, string>) => invoke<void>("keymap_set", { value });
/** Tabs of the last run, in the format of `lib/workspace.ts`. Stays on this device. */
export const sessionGet = () => invoke<JsonValue>("session_get");
export const sessionSet = (value: JsonValue) => invoke<void>("session_set", { value });
/** Combination that brings the window to the front from any program. Empty turns it off. */
export const globalShortcutSet = (combo: string) => invoke<void>("global_shortcut_set", { combo });
/** Notification of the system. Use `announce`, which follows the preferences. */
export const notificationShow = (notice: { title: string; body: string; target: string }) => invoke<void>("notification_show", { notice });

// SSH
export const sshConfigPreview = (path: string | null) => invoke<SshConfigEntry[]>("ssh_config_preview", { path });
/** Imports the chosen aliases, also creating the jump hosts they need. */
export const sshConfigImport = (path: string | null, aliases: string[]) =>
  invoke<Host[]>("ssh_config_import", { path, aliases });
/**
 * WinSCP hosts, DBeaver databases or credentials; a null `path` searches the program's default location.
 * Fails with `wrongPassword` if the file needs a password. `groupId` is the project of what has no folder.
 */
export const importPreview = (source: ImportSource, path: string | null, password: string | null, groupId: string | null) =>
  invoke<ImportPreview>("import_preview", { source, path, password, groupId });
/** Creates the chosen ones, with folders, jump hosts and passwords (which go straight to the vault). */
export const importRun = (source: ImportSource, path: string | null, ids: string[], password: string | null, groupId: string | null) =>
  invoke<ImportSummary>("import_run", { source, path, ids, password, groupId });
export const sshConnections = () => invoke<ConnectionInfo[]>("ssh_connections");
export const sshDisconnect = (hostId: string) => invoke<void>("ssh_disconnect", { hostId });
export const sshAnswerHostKey = (requestId: string, accept: boolean) =>
  invoke<void>("ssh_answer_host_key", { requestId, accept });
/** `null` cancels the authentication. */
export const sshAnswerPrompt = (requestId: string, answers: string[] | null) =>
  invoke<void>("ssh_answer_prompt", { requestId, answers });
/** Forgets the accepted key, after the user has checked the change. */
export const sshForgetHostKey = (address: string, port: number) =>
  invoke<void>("ssh_forget_host_key", { address, port });

// Terminal
export type TerminalSource = { type: "ssh"; hostId: string; cwd: string | null } | { type: "local"; cwd: string | null; /** Saved profile or shell; without one, the default. */ profile?: string | null } | { /** Saved Telnet or serial connection. */ type: "connection"; connectionId: string } | { type: "container"; source: ContainerSource; containerId: string; /** Only for the title. */ name: string };
/**
 * Output as `ArrayBuffer`, control as `TerminalEvent`. The consumer must acknowledge the bytes
 * already drawn with `terminalAck`; otherwise the core stops reading (backpressure).
 */
export const terminalOpen = (
  source: TerminalSource,
  size: TerminalSize,
  onMessage: (message: ArrayBuffer | TerminalEvent) => void,
) => invoke<OpenedTerminal>("terminal_open", { source, size, channel: channel(onMessage) });
export const serialPorts = () => invoke<SerialPort[]>("serial_ports");
/** Port chosen on this computer for a saved serial connection; it never syncs. */
export const serialPortGet = (connectionId: string) => invoke<string | null>("serial_port_get", { connectionId });
export const serialPortSet = (connectionId: string, port: string | null) => invoke<void>("serial_port_set", { connectionId, port });
/** Whether an X server answers on this computer. */
export const x11Status = () => invoke<X11Status>("x11_status");

/**
 * Opens a remote desktop and answers with its id once it is connected. Cancellable with `opCancel(opId)`.
 * Pictures, cursors and sound arrive as `ArrayBuffer`, in the format of `crates/desktop/src/wire.rs`, and the
 * rest as `DesktopEvent`. Each frame drawn must be acknowledged with `desktopAck`: the core waits for it and
 * then sends only the latest state of what changed.
 */
export const desktopOpen = (opId: string, connectionId: string, width: number, height: number, onMessage: (message: ArrayBuffer | DesktopEvent) => void) =>
  invoke<string>("desktop_open", { opId, connectionId, width, height, channel: channel(onMessage) });
/** Keys and pointer, in order. Ignored in view-only mode. */
export const desktopInput = (id: string, events: DesktopInput[]) => invoke<void>("desktop_input", { id, events });
/** Asks the remote computer for another resolution; it may refuse. */
export const desktopResize = (id: string, width: number, height: number) => invoke<void>("desktop_resize", { id, width, height });
export const desktopAck = (id: string) => invoke<void>("desktop_ack", { id });
/** Text copied on this computer. */
export const desktopClipboard = (id: string, text: string) => invoke<void>("desktop_clipboard", { id, text });
export const desktopClose = (id: string) => invoke<void>("desktop_close", { id });
/** Reads a `.rdp` file into a connection not yet saved. */
export const desktopReadRdp = (path: string) => invoke<RemoteDesktop>("desktop_read_rdp", { path });

/** Looks for the shells of this computer again. */
export const terminalShells = () => invoke<LocalShell[]>("terminal_shells");
/** Git branch of a folder. `null` outside a repository and on a host, like the two below. */
export const terminalBranch = (id: string, cwd: string) => invoke<string | null>("terminal_branch", { id, cwd });
/** Path on this computer of a file named in the output, if it exists. */
export const terminalFile = (id: string, cwd: string | null, path: string) => invoke<string | null>("terminal_file", { id, cwd, path });
export type CompletionSource = "command" | "path" | "folder" | "branch";
export const terminalComplete = (id: string, cwd: string | null, word: string, wanted: CompletionSource) =>
  invoke<Completion[]>("terminal_complete", { id, cwd, word, wanted });
export const terminalWrite = (id: string, data: string) => invoke<void>("terminal_write", { id, data });
/** Pastes a saved secret without going through the UI and without Enter. Several lines require bracketed paste. */
export const terminalPasteSecret = (id: string, secretId: string, bracketed: boolean) =>
  invoke<void>("terminal_paste_secret", { id, secretId, bracketed });
/** Fills the snippet in the core, quoting the credentials for the shell. `submit` also sends Enter. */
export const terminalSendSnippet = (id: string, call: SnippetCall, bracketed: boolean, submit: boolean) =>
  invoke<void>("terminal_send_snippet", { id, call, bracketed, submit });
export const terminalResize = (id: string, size: TerminalSize) => invoke<void>("terminal_resize", { id, size });
export const terminalAck = (id: string, bytes: number) => invoke<void>("terminal_ack", { id, bytes });
export const terminalClose = (id: string) => invoke<void>("terminal_close", { id });
/** Terminals a history request refers to. */
export type HistoryScope = { type: "all" } | { type: "local" } | { type: "host"; hostId: string };
/** `null` is the local terminal. Ignored by the core when the history is turned off. */
export const terminalHistoryAdd = (hostId: string | null, command: string) =>
  invoke<void>("terminal_history_add", { hostId, command });
/** Most recent first, without repeated commands. */
export const terminalHistory = (scope: HistoryScope, search: string, limit: number) =>
  invoke<CommandHistoryItem[]>("terminal_history", { scope, search, limit });
export const terminalHistoryClear = (scope: HistoryScope) => invoke<void>("terminal_history_clear", { scope });
export type TerminalClip = { type: "empty" } | { type: "text"; text: string } | { type: "files"; paths: string[] };
/** What to paste in a terminal. An image in the clipboard is saved and comes as the path of its file. */
export const terminalClipboard = () => invoke<TerminalClip>("terminal_clipboard");
/** Copies local files to a private folder of the host; answers with their paths there, in the same order. */
export const terminalSendFiles = (hostId: string, paths: string[]) => invoke<string[]>("terminal_send_files", { hostId, paths });
export interface SnippetResult {
  hostId: string;
  exitCode: number | null;
  stdout: string;
  stderr: string;
  error: string | null;
}
/** One result per host, as they finish. Cancelling ends those still running. */
export const snippetRun = (call: SnippetCall, hostIds: string[], opId: string, onResult: (r: SnippetResult) => void) =>
  invoke<void>("snippet_run", { call, hostIds, opId, channel: channel(onResult) });

// Tunnels
export const forwardList = () => invoke<ActiveForward[]>("forward_list");
export const forwardStart = (forward: Forward) => invoke<ActiveForward>("forward_start", { forward });
export const forwardStop = (id: string) => invoke<void>("forward_stop", { id });

// Files
/** An empty path opens the initial folder. On local Windows, "/" lists the drives. */
export const fileList = (dir: FileRef) => invoke<DirListing>("file_list", { dir });
export const fileCreateDir = (target: FileRef) => invoke<void>("file_create_dir", { target });
export const fileCreate = (target: FileRef) => invoke<void>("file_create", { target });
export const fileRename = (from: FileRef, toPath: string) => invoke<void>("file_rename", { from, toPath });
export const fileDelete = (targets: FileRef[]) => invoke<void>("file_delete", { targets });
export const fileChmod = (target: FileRef, mode: number, recursive: boolean) =>
  invoke<void>("file_chmod", { target, mode, recursive });
export const fileSearch = (dir: FileRef, text: string, opId: string, onFound: (entries: FileEntry[]) => void) =>
  invoke<void>("file_search", { dir, text, opId, channel: channel(onFound) });
export const fileReadText = (target: FileRef) => invoke<TextFile>("file_read_text", { target });
/** Fails with `remoteChanged` if `expected` does not match the server. `null` forces it. */
export const fileWriteText = (target: FileRef, content: string, expected: FileVersion | null) =>
  invoke<FileVersion>("file_write_text", { target, content, expected });
export const fileEditExternal = (target: FileRef) => invoke<void>("file_edit_external", { target });
/** Answer to `remoteChanged` in an external edit: writes over what is on the server. */
export const fileExternalOverwrite = (target: FileRef) => invoke<void>("file_external_overwrite", { target });
export const folderCompare = (source: FileRef, target: FileRef, direction: SyncDirection, opId: string) =>
  invoke<FolderChange[]>("folder_compare", { source, target, direction, opId });
export const folderApply = (source: FileRef, target: FileRef, changes: FolderChange[]) =>
  invoke<FolderOutcome>("folder_apply", { source, target, changes });

// Transfers
/** Full list and then only the changed items (at most ~5 times per second). */
export const transferSubscribe = (onUpdate: (items: TransferInfo[]) => void) =>
  invoke<void>("transfer_subscribe", { channel: channel(onUpdate) });
export const transferEnqueue = (requests: TransferRequest[]) => invoke<string[]>("transfer_enqueue", { requests });
export const transferPause = (id: string) => invoke<void>("transfer_pause", { id });
export const transferResume = (id: string) => invoke<void>("transfer_resume", { id });
export const transferRetry = (id: string) => invoke<void>("transfer_retry", { id });
export const transferCancel = (id: string) => invoke<void>("transfer_cancel", { id });
export const transferResolve = (id: string, policy: OverwritePolicy, applyToAll: boolean) =>
  invoke<void>("transfer_resolve", { id, policy, applyToAll });
export const transferClearFinished = () => invoke<void>("transfer_clear_finished");

// Databases
export const dbTest = (connection: DbConnection, password: string | null) =>
  invoke<string>("db_test", { connection, password });
/** Opens the session (and the tunnel, if any). One session per tab. */
export const dbOpen = (connectionId: string) => invoke<string>("db_open", { connectionId });
export const dbClose = (sessionId: string) => invoke<void>("db_close", { sessionId });
/** An empty `path` lists the root. */
export const dbChildren = (sessionId: string, path: string[]) =>
  invoke<DbNode[]>("db_children", { sessionId, path });
export const dbCompletion = (sessionId: string) => invoke<CompletionTable[]>("db_completion", { sessionId });
export const dbDdl = (sessionId: string, table: TableRef) => invoke<string>("db_ddl", { sessionId, table });
/** Start and end of the statement at `offset` (or the last one before it), as the core splits it. */
export const dbStatementAt = (driver: DbDriver, sql: string, offset: number) => invoke<[number, number] | null>("db_statement_at", { driver, sql, offset });
/** Statements that require typed confirmation. */
export const dbInspect = (sessionId: string, sql: string) => invoke<Danger[]>("db_inspect", { sessionId, sql });
/** `confirmations` carries the typed texts, in the order of `dbInspect`; the core checks again. */
export const dbExecute = (
  sessionId: string,
  sql: string,
  pageSize: number,
  confirmations: string[],
  onEvent: (event: QueryEvent) => void,
) => invoke<string>("db_execute", { sessionId, sql, pageSize, confirmations, channel: channel(onEvent) });
export const dbFetchMore = (queryId: string) => invoke<void>("db_fetch_more", { queryId });
/** Cancels on the server. */
export const dbCancel = (queryId: string) => invoke<void>("db_cancel", { queryId });
export const dbExplain = (sessionId: string, sql: string, analyze: boolean) =>
  invoke<string>("db_explain", { sessionId, sql, analyze });
export const dbPreviewEdits = (sessionId: string, table: TableRef, edits: RowEdit[]) =>
  invoke<string[]>("db_preview_edits", { sessionId, table, edits });
/** Applies in one transaction; any failure undoes everything. Returns the affected rows. */
export const dbApplyEdits = (sessionId: string, table: TableRef, edits: RowEdit[]) =>
  invoke<number>("db_apply_edits", { sessionId, table, edits });
export const dbExport = (
  sessionId: string,
  sql: string,
  format: ExportFormat,
  path: string,
  opId: string,
  onProgress: (p: JobProgress) => void,
) => invoke<void>("db_export", { sessionId, sql, format, path, opId, channel: channel(onProgress) });
export const dbCsvPreview = (path: string, delimiter: string | null) =>
  invoke<CsvPreview>("db_csv_preview", { path, delimiter });
export const dbCsvImport = (sessionId: string, options: CsvImport, opId: string, onProgress: (p: JobProgress) => void) =>
  invoke<number>("db_csv_import", { sessionId, options, opId, channel: channel(onProgress) });
export const dbHistory = (connectionId: string | null, search: string, limit: number) =>
  invoke<QueryHistoryItem[]>("db_history", { connectionId, search, limit });
export const dbHistoryClear = (connectionId: string | null) => invoke<void>("db_history_clear", { connectionId });
export const dbDump = (connectionId: string, path: string, opId: string, onProgress: (p: JobProgress) => void) =>
  invoke<void>("db_dump", { connectionId, path, opId, channel: channel(onProgress) });
/** In production requires `confirmation` equal to the connection's name. */
export const dbRestore = (
  connectionId: string,
  path: string,
  confirmation: string | null,
  opId: string,
  onProgress: (p: JobProgress) => void,
) => invoke<void>("db_restore", { connectionId, path, confirmation, opId, channel: channel(onProgress) });

// Notes
export const notebookList = () => invoke<Notebook[]>("notebook_list");
/** An empty id creates. */
export const notebookSave = (value: Notebook) => invoke<Notebook>("notebook_save", { value });
/** Permanent, with everything in it. */
export const notebookDelete = (id: string) => invoke<void>("notebook_delete", { id });
export const notesTree = (notebookId: string) => invoke<NotesTree>("notes_tree", { notebookId });
export const noteGet = (id: string) => invoke<NoteDoc>("note_get", { id });
/** A name already in use in the folder gets a number. */
export const noteCreate = (notebookId: string, folderId: string | null, name: string, format: NoteFormat, body: string) =>
  invoke<NoteDoc>("note_create", { notebookId, folderId, name, format, body });
/** Fails with `remoteChanged` if the text is no longer that of `revision`. */
export const noteSave = (id: string, body: string, revision: string) => invoke<NoteSaved>("note_save", { id, body, revision });
/** Creates the missing folders of a path such as `Daily/2026`. `null` is the root. */
export const noteFolderEnsure = (notebookId: string, path: string) => invoke<NoteFolder | null>("note_folder_ensure", { notebookId, path });
/** Returns how many notes had links rewritten. */
export const notesRename = (item: NoteItemRef, name: string, updateLinks: boolean) => invoke<number>("notes_rename", { item, name, updateLinks });
export const notesMove = (items: NoteItemRef[], folderId: string | null) => invoke<number>("notes_move", { items, folderId });
export const notesTrash = (items: NoteItemRef[]) => invoke<void>("notes_trash", { items });
/** To `folderId`; with `null`, to where each one was, or to the root if that folder is gone. */
export const notesRestore = (items: NoteItemRef[], folderId: string | null = null) => invoke<void>("notes_restore", { items, folderId });
/** Permanently deletes items of the trash. */
export const notesPurge = (items: NoteItemRef[]) => invoke<void>("notes_purge", { items });
export const noteLinks = (id: string) => invoke<NoteLinks>("note_links", { id });
/** Mentions of the name or of an alias that are not links. */
export const noteUnlinked = (id: string) => invoke<NoteMatches[]>("note_unlinked", { id });
export const noteAnchors = (id: string) => invoke<NoteAnchors>("note_anchors", { id });
/** Targets as `path#subpath`, without the alias. One answer per target. */
export const notesResolve = (notebookId: string, from: string | null, targets: string[]) =>
  invoke<(NoteTarget | null)[]>("notes_resolve", { notebookId, from, targets });
/** Shortest text for a `[[link]]` to the item. */
export const notesLinkText = (from: string | null, item: NoteItemRef) => invoke<string>("notes_link_text", { from, item });
export const notesTags = (notebookId: string) => invoke<NoteTag[]>("notes_tags", { notebookId });
export const notesProperties = (notebookId: string) => invoke<NoteProperty[]>("notes_properties", { notebookId });
export const notesPropertyValues = (notebookId: string, name: string) => invoke<string[]>("notes_property_values", { notebookId, name });
/** Obsidian's search syntax. `null` searches every notebook. */
export const notesSearch = (notebookId: string | null, query: string, limit: number) =>
  invoke<NoteMatches[]>("notes_search", { notebookId, query, limit });
export const notesGraph = (notebookId: string, options: NoteGraphOptions) => invoke<NoteGraph>("notes_graph", { notebookId, options });
/** Notes with a `portopus://host/<id>` or `portopus://database/<id>` link. */
export const notesForEntity = (kind: "host" | "database", id: string) => invoke<NoteMeta[]>("notes_for_entity", { kind, id });
/** `source` is the YAML of the base; `view` null is the first; `context` is the note that shows it. */
export const notesBaseQuery = (notebookId: string, source: string, view: string | null, context: string | null) =>
  invoke<BaseResult>("notes_base_query", { notebookId, source, view, context, offsetMinutes: -new Date().getTimezoneOffset() });
export const noteFileAdd = (notebookId: string, folderId: string | null, name: string, data: Uint8Array) =>
  invoke<NoteFile>("note_file_add", data, {
    headers: { "x-notebook": encodeURIComponent(notebookId), "x-name": encodeURIComponent(name), ...(folderId ? { "x-folder": encodeURIComponent(folderId) } : {}) },
  });
/** Attaches a file from the disk. */
export const noteFileAddPath = (notebookId: string, folderId: string | null, path: string) =>
  invoke<NoteFile>("note_file_add_path", { notebookId, folderId, path });
/** `notFound` with detail `contentPending` when the content has not been synced yet. */
export const noteFileRead = (id: string) => invoke<ArrayBuffer>("note_file_read", { id });
/** Writes a decrypted copy to the disk. */
export const noteFileExport = (id: string, path: string) => invoke<void>("note_file_export", { id, path });
export const noteVersions = (id: string) => invoke<NoteVersion[]>("note_versions", { id });
export const noteVersion = (versionId: string) => invoke<string>("note_version", { versionId });
/** Keeps the current text in the history, before replacing it. */
export const noteVersionKeep = (id: string) => invoke<void>("note_version_keep", { id });
/** Vaults registered in the Obsidian of this computer. */
export const obsidianVaults = () => invoke<ObsidianVault[]>("obsidian_vaults");
export const obsidianPreview = (path: string, notebookId: string | null, opId: string) =>
  invoke<ObsidianPreview>("obsidian_preview", { path, notebookId, opId });
export const obsidianImport = (options: ObsidianImport, opId: string, onProgress: (p: JobProgress) => void) =>
  invoke<ObsidianReport>("obsidian_import", { options, opId, channel: channel(onProgress) });
/** To a new or empty folder, which Obsidian can open. */
export const notesExport = (notebookId: string, path: string, opId: string, onProgress: (p: JobProgress) => void) =>
  invoke<ObsidianReport>("notes_export", { notebookId, path, opId, channel: channel(onProgress) });

// API client
/** Those of the vault and those linked to a folder. */
export const apiCollections = () => invoke<ApiCollection[]>("api_collections");
/** An empty id creates. Literal values of secret fields are moved to the vault and come back empty, with `secretId`. */
export const apiCollectionSave = (value: ApiCollection) => invoke<ApiCollection>("api_collection_save", { value });
/** A linked collection is only unlinked: its files stay. */
export const apiCollectionDelete = (id: string) => invoke<void>("api_collection_delete", { id });
export const apiCollectionDuplicate = (id: string) => invoke<ApiCollection>("api_collection_duplicate", { id });
export const apiTree = (collectionId: string) => invoke<ApiTree>("api_tree", { collectionId });
export const apiFolderSave = (value: ApiFolder) => invoke<ApiFolder>("api_folder_save", { value });
export const apiRequestGet = (collectionId: string, id: string) => invoke<ApiRequestDoc>("api_request_get", { collectionId, id });
/** Fails with `conflict` if the request changed since `revision`; `null` overwrites. The draft goes away. */
export const apiRequestSave = (value: ApiRequest, revision: string | null) => invoke<ApiRequestDoc>("api_request_save", { value, revision });
/** Unsaved edit, which survives closing the app. `null` drops it. */
export const apiDraftSet = (collectionId: string, id: string, draft: ApiRequest | null) => invoke<void>("api_draft_set", { collectionId, id, draft });
/** Moves within a collection, before `before` or to the end. */
export const apiItemsMove = (collectionId: string, items: ApiItemRef[], folderId: string | null, before: ApiItemRef | null) =>
  invoke<void>("api_items_move", { collectionId, items, folderId, before });
export const apiItemsDelete = (collectionId: string, items: ApiItemRef[]) => invoke<void>("api_items_delete", { collectionId, items });
export const apiItemDuplicate = (collectionId: string, item: ApiItemRef) => invoke<ApiItemRef>("api_item_duplicate", { collectionId, item });
/** Requests of every collection, by name, address or method. */
export const apiSearch = (query: string, limit: number) => invoke<ApiSearchHit[]>("api_search", { query, limit });
export const apiExamples = (collectionId: string, requestId: string) => invoke<ApiExample[]>("api_examples", { collectionId, requestId });
export const apiExampleSave = (value: ApiExample) => invoke<ApiExample>("api_example_save", { value });
export const apiExampleDelete = (collectionId: string, id: string) => invoke<void>("api_example_delete", { collectionId, id });
/** Those of a collection come with the ones available to all, globals included. `null` lists every one. */
export const apiEnvironments = (collectionId: string | null) => invoke<ApiEnvironment[]>("api_environments", { collectionId });
export const apiEnvironmentSave = (value: ApiEnvironment) => invoke<ApiEnvironment>("api_environment_save", { value });
export const apiEnvironmentDelete = (id: string) => invoke<void>("api_environment_delete", { id });
/** Active environment and values of this computer. */
export const apiLocalGet = (collectionId: string) => invoke<ApiLocal>("api_local_get", { collectionId });
export const apiEnvironmentSelect = (collectionId: string, environmentId: string | null) => invoke<void>("api_environment_select", { collectionId, environmentId });
/** `scope`: "collection", "globals" or the id of an environment. `null` goes back to the shared value. */
export const apiLocalValueSet = (collectionId: string, scope: string, key: string, value: ApiValue | null, secret: boolean) =>
  invoke<void>("api_local_value_set", { collectionId, scope, key, value, secret });
/** Those a request sees, already in order of precedence and without repeated names. */
export const apiVariables = (collectionId: string, folderId: string | null, environmentId: string | null) =>
  invoke<ApiVisibleVariable[]>("api_variables", { collectionId, folderId, environmentId });
/** Scripts that came from outside, to read before allowing. */
export const apiScripts = (collectionId: string) => invoke<ApiScriptText[]>("api_scripts", { collectionId });
export const apiScriptsAllow = (collectionId: string, allow: boolean) => invoke<void>("api_scripts_allow", { collectionId, allow });

/** Resolves even when the network fails: see `ApiResult.failure`. Rejects only if there was nothing to send. */
export const apiSend = (call: ApiCall, opId: string, onEvent: (e: ApiSendEvent) => void) =>
  invoke<ApiResult>("api_send", { call, opId, channel: channel(onEvent) });
/** Local files picked in the system dialog, for a form, a body or a `.proto`. In a linked collection, only these are read. */
export const apiFilesAllow = (collectionId: string, paths: string[]) => invoke<void>("api_files_allow", { collectionId, paths });
/** Body kept by the core: formatted, filtered by JSONPath or XPath, cut at `limit` characters. */
export const apiResponseText = (responseId: string, pretty: boolean, filter: string, limit: number) =>
  invoke<ApiBodyText>("api_response_text", { responseId, pretty, filter, limit });
export const apiResponseBytes = (responseId: string) => invoke<ArrayBuffer>("api_response_bytes", { responseId });
export const apiResponseSave = (responseId: string, path: string) => invoke<void>("api_response_save", { responseId, path });
export const apiResponseClose = (responseId: string) => invoke<void>("api_response_close", { responseId });
/** Shows the HTML of the response, or that of `pm.visualizer`, in a window without access to the app. */
export const apiPreviewOpen = (responseId: string) => invoke<void>("api_preview_open", { responseId });
export const apiCertificateTrust = (collectionId: string, address: string, fingerprint: string | null) =>
  invoke<void>("api_certificate_trust", { collectionId, address, fingerprint });
/** Gets a token through the browser or directly, as `auth` says, and keeps it in the vault. */
export const apiOauth2Token = (call: ApiCall, opId: string) => invoke<ApiAuth>("api_oauth2_token", { call, opId });

/** WebSocket or gRPC. The conversation lasts until it is closed by one of the sides. */
export const apiStreamOpen = (call: ApiCall, opId: string, onEvent: (e: ApiStreamEvent) => void) =>
  invoke<string>("api_stream_open", { call, opId, channel: channel(onEvent) });
export const apiStreamSend = (streamId: string, data: string, binary: boolean) => invoke<void>("api_stream_send", { streamId, data, binary });
/** `finish` only says there is nothing else to send, for a gRPC client stream. */
export const apiStreamClose = (streamId: string, finish: boolean) => invoke<void>("api_stream_close", { streamId, finish });
export const apiGrpcServices = (call: ApiCall, opId: string) => invoke<ApiGrpcService[]>("api_grpc_services", { call, opId });

export const apiHistory = (collectionId: string | null, search: string, limit: number) => invoke<ApiHistoryItem[]>("api_history", { collectionId, search, limit });
export const apiHistoryGet = (id: string) => invoke<ApiHistoryEntry>("api_history_get", { id });
export const apiHistoryClear = (collectionId: string | null) => invoke<void>("api_history_clear", { collectionId });
export const apiCookies = (collectionId: string) => invoke<ApiCookie[]>("api_cookies", { collectionId });
export const apiCookieSet = (collectionId: string, cookie: ApiCookie) => invoke<void>("api_cookie_set", { collectionId, cookie });
/** `null` deletes all. */
export const apiCookieDelete = (collectionId: string, cookie: ApiCookie | null) => invoke<void>("api_cookie_delete", { collectionId, cookie });

export const apiCodeTargets = () => invoke<ApiCodeTarget[]>("api_code_targets");
/** Variables are replaced; secrets only with `secrets`, and as `***` otherwise. */
export const apiCode = (call: ApiCall, target: string, secrets: boolean) => invoke<string>("api_code", { call, target, secrets });
/** Request described by a cURL command, or `null` if the text is not one. */
export const apiParseCurl = (text: string) => invoke<ApiRequest | null>("api_parse_curl", { text });

export const apiImportPreview = (source: ApiImportSource, options: ApiImportOptions) => invoke<ApiImportPreview>("api_import_preview", { source, options });
export const apiImport = (source: ApiImportSource, options: ApiImportOptions, ids: string[]) => invoke<ApiImportSummary>("api_import", { source, options, ids });
/** `path`: a file, or a folder in the formats made of several files. */
export const apiExport = (collectionId: string, path: string, options: ApiExportOptions) => invoke<ApiExportSummary>("api_export", { collectionId, path, options });
export const apiEnvironmentExport = (id: string, path: string, secrets: boolean) => invoke<ApiExportSummary>("api_environment_export", { id, path, secrets });
/** Compares the collection with a newer version of its specification. `null` reads it again from where it came. */
export const apiSpecCompare = (collectionId: string, source: ApiImportSource | null) => invoke<ApiSpecChange[]>("api_spec_compare", { collectionId, source });
export const apiSpecApply = (collectionId: string, source: ApiImportSource | null, choices: ApiSpecChoice[]) =>
  invoke<ApiImportSummary>("api_spec_apply", { collectionId, source, choices });

/** Moves a collection of the vault to a new or empty folder. */
export const apiLinkCreate = (collectionId: string, path: string) => invoke<ApiCollection>("api_link_create", { collectionId, path });
/** Opens a folder that already has a collection. */
export const apiLinkOpen = (path: string) => invoke<ApiCollection>("api_link_open", { path });
/** Brings the collection to the vault. The files stay. */
export const apiLinkDetach = (collectionId: string) => invoke<ApiCollection>("api_link_detach", { collectionId });
export const apiLinkLocate = (collectionId: string, path: string) => invoke<ApiCollection>("api_link_locate", { collectionId, path });

/** Runs a collection. Resolves at the end, also when cancelled. */
export const apiRun = (options: ApiRunOptions, opId: string, onEvent: (e: ApiRunEvent) => void) =>
  invoke<ApiRunSummary>("api_run", { options, opId, channel: channel(onEvent) });
/** Last run with this id, while the app is open. */
export const apiRunReport = (runId: string, path: string, format: ApiReportFormat) => invoke<void>("api_run_report", { runId, path, format });

// Sync
export const syncStatus = () => invoke<SyncStatus>("sync_status");
/** Sets up or changes the provider. `migrate` copies the data from the current provider. */
export const syncConfigure = (config: SyncProviderConfig, migrate: boolean) =>
  invoke<void>("sync_configure", { config, migrate });
/** Connects to a vault that already exists at the provider, with its master password. */
export const syncJoin = (config: SyncProviderConfig, password: string) =>
  invoke<void>("sync_join", { config, password });
/** Opens the system browser and waits for the redirect. */
export const syncOauth = (service: OAuthService) => invoke<void>("sync_oauth", { service });
export const syncOauthConfigured = () => invoke<OAuthService[]>("sync_oauth_configured");
export const syncDisable = () => invoke<void>("sync_disable");
export const syncNow = () => invoke<void>("sync_now");
export const syncSetIncludeSecrets = (enabled: boolean) => invoke<void>("sync_set_include_secrets", { enabled });
export const syncDevices = () => invoke<SyncDevice[]>("sync_devices");
export const syncRemoveDevice = (id: string) => invoke<void>("sync_remove_device", { id });
/** Generates a new sync key and rewrites the data; the other devices have to join again. */
export const syncRotateKey = (password: string) => invoke<void>("sync_rotate_key", { password });
export const syncConflicts = () => invoke<SyncConflict[]>("sync_conflicts");
export const syncRestoreConflict = (id: string) => invoke<void>("sync_restore_conflict", { id });
export const syncDismissConflict = (id: string) => invoke<void>("sync_dismiss_conflict", { id });
export const backupExport = (path: string, password: string) => invoke<void>("backup_export", { path, password });
export const backupImport = (path: string, password: string) => invoke<void>("backup_import", { path, password });

// General
/** Cancels any operation started with `opId`. */
export const opCancel = (opId: string) => invoke<void>("op_cancel", { opId });
/** False when this version was built without an update server. */
export const updatesEnabled = () => invoke<boolean>("updates_enabled");
/** Closes the core when the installer is going to end the process. True if it closed: only a restart is left. */
export const updatePrepare = () => invoke<boolean>("update_prepare");
export const updateRestart = () => invoke<void>("update_restart");

// Git accounts. `connect: false`, of the automatic refresh, never opens an SSH connection.
export const forgeCapabilities = (kind: ForgeKind) => invoke<ForgeCapabilities>("forge_capabilities", { kind });
/** `account` may not have been saved yet; `token` replaces the saved one. */
export const forgeTest = (account: ForgeAccount, token: string | null, opId: string) => invoke<ForgeTest>("forge_test", { account, token, opId });
export const forgeInbox = (accountId: string, connect: boolean, opId: string) => invoke<ForgeInbox>("forge_inbox", { accountId, connect, opId });
export const forgePulls = (accountId: string, filter: PullFilter, connect: boolean, opId: string) =>
  invoke<PullPage>("forge_pulls", { accountId, filter, connect, opId });
export const forgePull = (accountId: string, pull: PullRef, connect: boolean, opId: string) =>
  invoke<PullDetail>("forge_pull", { accountId, pull, connect, opId });
export const forgeThreads = (accountId: string, pull: PullRef, connect: boolean, opId: string) =>
  invoke<PullThread[]>("forge_threads", { accountId, pull, connect, opId });
export const forgeDiff = (accountId: string, pull: PullRef, connect: boolean, opId: string) =>
  invoke<PullDiff>("forge_diff", { accountId, pull, connect, opId });
export const forgePipeline = (accountId: string, pipeline: PipelineRef, connect: boolean, opId: string) =>
  invoke<Pipeline>("forge_pipeline", { accountId, pipeline, connect, opId });
/** `project` is the one of the pipeline. */
export const forgeJobLog = (accountId: string, project: string, job: string, connect: boolean, opId: string) =>
  invoke<JobLog>("forge_job_log", { accountId, project, job, connect, opId });
/** After `timeout` or `network` it may have been done: read the pull again before repeating. */
export const forgeAct = (accountId: string, pull: PullRef, action: PullAction, password: string | null, opId: string) =>
  invoke<null>("forge_act", { accountId, pull, action, password, opId });
export const forgeRunJob = (accountId: string, project: string, job: string, action: JobAction, opId: string) =>
  invoke<null>("forge_run_job", { accountId, project, job, action, opId });
export const forgeProjects = (accountId: string, text: string, connect: boolean, opId: string) =>
  invoke<ForgeProject[]>("forge_projects", { accountId, text, connect, opId });
export const forgeProject = (accountId: string, project: string, connect: boolean, opId: string) =>
  invoke<ProjectDetail>("forge_project", { accountId, project, connect, opId });
export const forgeBranches = (accountId: string, project: string, text: string, connect: boolean, opId: string) =>
  invoke<ForgeBranch[]>("forge_branches", { accountId, project, text, connect, opId });
/** Who can review or be responsible for something in the project. */
export const forgePeople = (accountId: string, project: string, text: string, connect: boolean, opId: string) =>
  invoke<ForgePerson[]>("forge_people", { accountId, project, text, connect, opId });
export const forgePipelines = (accountId: string, project: string, connect: boolean, opId: string) =>
  invoke<PipelineSummary[]>("forge_pipelines", { accountId, project, connect, opId });
/** As in `forgeAct`, after `timeout` or `network` it may have been created. */
export const forgeCreatePull = (accountId: string, pull: NewPull, opId: string) => invoke<CreatedPull>("forge_create_pull", { accountId, pull, opId });
export const forgeIssues = (accountId: string, filter: IssueFilter, connect: boolean, opId: string) =>
  invoke<IssuePage>("forge_issues", { accountId, filter, connect, opId });
export const forgeIssue = (accountId: string, issue: IssueRef, connect: boolean, opId: string) =>
  invoke<IssueDetail>("forge_issue", { accountId, issue, connect, opId });
export const forgeIssueThreads = (accountId: string, issue: IssueRef, connect: boolean, opId: string) =>
  invoke<PullThread[]>("forge_issue_threads", { accountId, issue, connect, opId });
export const forgeActOnIssue = (accountId: string, issue: IssueRef, action: IssueAction, opId: string) =>
  invoke<null>("forge_act_on_issue", { accountId, issue, action, opId });
export const forgeCreateIssue = (accountId: string, issue: NewIssue, opId: string) => invoke<IssueRef>("forge_create_issue", { accountId, issue, opId });

/** Never cancelled: the old token is revoked before the new one arrives. False when the other devices will not get it by the sync. */
export const forgeRenewToken = (accountId: string, expiresOn: string) => invoke<boolean>("forge_renew_token", { accountId, expiresOn });

// Observability. Those with `opId` are cancelled with `opCancel`.
export const observeCapabilities = () => invoke<AllCapabilities>("observe_capabilities");
/** `source` may not have been saved yet; `secret` replaces the saved one. */
export const observeTest = (source: ObserveSource, secret: string | null, opId: string) =>
  invoke<SourceInfo>("observe_test", { source, secret, opId });
/** `connect: false`, of the automatic refresh, never opens an SSH connection. */
export const observeQuery = (request: QueryRequest, connect: boolean, opId: string) =>
  invoke<QueryResult>("observe_query", { request, connect, opId });
export const observeCatalog = (source: SourceRef, request: CatalogRequest, opId: string) =>
  invoke<CatalogItem[]>("observe_catalog", { source, request, opId });
export const observeCatalogDraft = (source: ObserveSource, secret: string | null, request: CatalogRequest, opId: string) =>
  invoke<CatalogItem[]>("observe_catalog_draft", { source, secret, request, opId });
/** Most recent occurrence of `ErrorGroup.id` in the period. */
export const observeError = (source: SourceRef, id: string, range: TimeRange, opId: string) =>
  invoke<ErrorDetail>("observe_error", { source, id, range, opId });
export const observeTrace = (source: SourceRef, traceId: string, range: TimeRange, opId: string) =>
  invoke<Trace>("observe_trace", { source, traceId, range, opId });
export const observeOverview = (source: SourceRef, service: string, range: TimeRange, maxPoints: number, opId: string) =>
  invoke<ServiceOverview>("observe_overview", { source, service, range, maxPoints, opId });
/** Names in the sources and in the connected hosts. Never opens an SSH connection. */
export const observeSearch = (text: string, opId: string) => invoke<SearchResult>("observe_search", { text, opId });
/** `null` when the host is not connected. */
export const observeHostSummary = (hostId: string) => invoke<HostSummary | null>("observe_host_summary", { hostId });
export const dashboardExport = (id: string, path: string) => invoke<void>("dashboard_export", { id, path });
export const dashboardImport = (path: string) => invoke<Dashboard>("dashboard_import", { path });

// Containers. Those with `opId` are cancelled with `opCancel`.
/** Engines found so far: installed ones only. `refresh` looks again before answering, without turning anything on. */
export const containerEngines = (refresh: boolean) => invoke<ContainerEngineInfo[]>("container_engines", { refresh });
/**
 * Follows an engine until it is cancelled; fails if the connection drops. Turns on a distribution
 * that is off and connects to the host, so it only runs when the user chose that engine.
 */
export const containerWatch = (source: ContainerSource, opId: string, onEvent: (e: ContainerEvent) => void) =>
  invoke<void>("container_watch", { source, opId, channel: channel(onEvent) });
/**
 * One result per id. Without `confirmed`, removing, and stopping or restarting in production, fail
 * with `confirmationRequired` before doing anything.
 */
export const containerAction = (source: ContainerSource, ids: string[], action: ContainerAction, confirmed: boolean) =>
  invoke<ContainerOutcome[]>("container_action", { source, ids, action, confirmed });
export const containerInspect = (source: ContainerSource, id: string) => invoke<ContainerDetail>("container_inspect", { source, id });
/** Value of a variable. Only by explicit user action. */
export const containerEnv = (source: ContainerSource, id: string, name: string) => invoke<string>("container_env", { source, id, name });
/** The last `tail` lines and then the new ones, in batches. Ends when the container stops. */
export const containerLogs = (source: ContainerSource, id: string, tail: number, opId: string, onLines: (lines: ContainerLogLine[]) => void) =>
  invoke<void>("container_logs", { source, id, tail, opId, channel: channel(onLines) });
export const containerResources = (source: ContainerSource) => invoke<ContainerResources>("container_resources", { source });
/** Never forces. `ids` are the names in the case of volumes. */
export const containerResourceRemove = (source: ContainerSource, kind: ContainerResourceKind, ids: string[]) =>
  invoke<ContainerOutcome[]>("container_resource_remove", { source, kind, ids });

// Boards of Jira, Azure DevOps and Trello. What reads takes an `opId` for `opCancel`; what writes always goes to the end.
export const boardCapabilities = () => invoke<Record<BoardTool, BoardCapabilities>>("board_capabilities");
/** `account` may not have been saved yet; `secret` replaces the saved token. */
export const boardTest = (account: BoardAccount, secret: string | null, opId: string) => invoke<BoardUser>("board_test", { account, secret, opId });
export const boardList = (accountId: string, opId: string) => invoke<BoardInfo[]>("board_list", { accountId, opId });
export const boardOpen = (accountId: string, boardId: string, opId: string) => invoke<Board>("board_open", { accountId, boardId, opId });
export const boardCards = (accountId: string, boardId: string, scope: CardScope, opId: string) =>
  invoke<CardPage>("board_cards", { accountId, boardId, scope, opId });
export const boardCard = (accountId: string, boardId: string, cardId: string, opId: string) =>
  invoke<Card>("board_card", { accountId, boardId, cardId, opId });
/** How the card would get to the column; nothing is moved. */
export const boardMovePlan = (accountId: string, boardId: string, request: MoveRequest, opId: string) =>
  invoke<MovePlan>("board_move_plan", { accountId, boardId, request, opId });
/** A rejection means that nothing changed. The card may stop on the way: see `stop`. */
export const boardMove = (accountId: string, boardId: string, request: MoveRequest) => invoke<MoveResult>("board_move", { accountId, boardId, request });
export const boardCardEdit = (accountId: string, boardId: string, cardId: string, change: CardChange) =>
  invoke<CardSummary>("board_card_edit", { accountId, boardId, cardId, change });
export const boardComment = (accountId: string, cardId: string, markdown: string) => invoke<CardComment>("board_comment", { accountId, cardId, markdown });
/** All the checklists of the card after the change. */
export const boardChecklist = (accountId: string, cardId: string, change: ChecklistChange) => invoke<Checklist[]>("board_checklist", { accountId, cardId, change });
export const boardChildAdd = (accountId: string, boardId: string, cardId: string, title: string) =>
  invoke<CardChild>("board_child_add", { accountId, boardId, cardId, title });
export const boardHistory = (accountId: string, boardId: string, cardId: string, opId: string) =>
  invoke<CardHistory>("board_history", { accountId, boardId, cardId, opId });
/** Sends a file of the disk. */
export const boardAttach = (accountId: string, boardId: string, cardId: string, path: string) =>
  invoke<CardAttachment>("board_attach", { accountId, boardId, cardId, path });
export const boardAttachmentRead = (accountId: string, boardId: string, cardId: string, attachmentId: string, opId: string) =>
  invoke<ArrayBuffer>("board_attachment_read", { accountId, boardId, cardId, attachmentId, opId });
export const boardAttachmentSave = (accountId: string, boardId: string, cardId: string, attachmentId: string, path: string) =>
  invoke<void>("board_attachment_save", { accountId, boardId, cardId, attachmentId, path });
/** `mark` is the one of the last answer. Without it there are no news. */
export const boardInbox = (accountId: string, mark: InboxMark | null, opId: string) => invoke<BoardInbox>("board_inbox", { accountId, mark, opId });
export const boardFind = (accountId: string, text: string, opId: string) => invoke<FoundCard[]>("board_find", { accountId, text, opId });
/** A board where a card found by itself can be opened, one of `preferred` if possible. */
export const boardLocate = (accountId: string, cardId: string, preferred: string[], opId: string) => invoke<string>("board_locate", { accountId, cardId, preferred, opId });
export const boardBranch = (folder: string, name: string) => invoke<BranchStart>("board_branch", { folder, name });
export const boardCardTypes = (accountId: string, boardId: string, opId: string) => invoke<CardTypeInfo[]>("board_card_types", { accountId, boardId, opId });
/** Required fields beyond the title. */
export const boardNewCardFields = (accountId: string, projectId: string, typeId: string, opId: string) =>
  invoke<CardField[]>("board_new_card_fields", { accountId, projectId, typeId, opId });
/** After `timeout` or `network` the card may exist: look before trying again. */
export const boardCardCreate = (accountId: string, boardId: string, card: NewCard) => invoke<CreateResult>("board_card_create", { accountId, boardId, card });
export const boardPeople = (accountId: string, boardId: string, text: string, opId: string) =>
  invoke<BoardUser[]>("board_people", { accountId, boardId, text, opId });
export const boardLabels = (accountId: string, boardId: string, text: string, opId: string) =>
  invoke<CardLabel[]>("board_labels", { accountId, boardId, text, opId });
export const boardPriorities = (accountId: string, boardId: string, opId: string) => invoke<NamedItem[]>("board_priorities", { accountId, boardId, opId });

// Server for the AI agents
export const mcpStatus = () => invoke<McpStatus>("mcp_status");
export const mcpConfigGet = () => invoke<McpConfig>("mcp_config_get");
export const mcpConfigSet = (value: McpConfig) => invoke<void>("mcp_config_set", { value });
/** Fails with `conflict`, and the port in `detail`, when another program uses the port. */
export const mcpStart = () => invoke<void>("mcp_start");
export const mcpStop = () => invoke<void>("mcp_stop");
/** Token of the HTTP address. `reset` makes another, and the old one stops working. */
export const mcpToken = (reset: boolean) => invoke<string>("mcp_token", { reset });
/** Newest first. */
export const mcpActivity = () => invoke<McpActivity[]>("mcp_activity");
export const mcpActivityClear = () => invoke<void>("mcp_activity_clear");
export const mcpAnswer = (id: string, answer: McpAnswer) => invoke<void>("mcp_answer", { id, answer });

// What a phone does in its own way
/** Paths of copies made into the app. `keep` when one of them will be saved in a record. */
export const devicePick = (options: { multiple: boolean; directory: boolean; keep: boolean }) => invoke<string[]>("device_pick", { options });
/** Where the core writes; `null` when the dialog was closed. `device_deliver` takes it to the place that was chosen. */
export const devicePickSave = (name: string, directory: boolean) => invoke<string | null>("device_pick_save", { name, directory });
export const deviceDeliver = (path: string, written: boolean) => invoke<void>("device_deliver", { path, written });
/** `color` as `#rrggbb`. */
export const deviceBars = (color: string, dark: boolean) => invoke<void>("device_bars", { color, dark });
/** `raw`: the keyboard of the screen neither corrects nor learns. `show` opens it. */
export const deviceKeys = (raw: boolean, show: boolean) => invoke<void>("device_keys", { raw, show });
/** Leaves the screen without ending what is open. */
export const deviceHide = () => invoke<void>("device_hide");
/** `null` when this is the latest one. */
export const deviceLatestVersion = () => invoke<{ version: string; url: string } | null>("device_latest_version");
