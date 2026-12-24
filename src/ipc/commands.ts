/**
 * Contract between the UI and the core. Each function corresponds to a Tauri command with the same
 * name in snake_case and the same arguments. Errors arrive as `AppError`.
 */
import { Channel, invoke } from "@tauri-apps/api/core";
import type { JsonValue } from "@/ipc/bindings/serde_json/JsonValue";
import type { OpenedTerminal } from "@/ipc/bindings/OpenedTerminal";
import type { LocalShell } from "@/ipc/bindings/LocalShell";
import type { Completion } from "@/ipc/bindings/Completion";
import type { ActiveForward } from "./bindings/ActiveForward";
import type { AuthPrompt } from "./bindings/AuthPrompt";
import type { CommandHistoryItem } from "./bindings/CommandHistoryItem";
import type { CompletionTable } from "./bindings/CompletionTable";
import type { ConnectionInfo } from "./bindings/ConnectionInfo";
import type { Credential } from "./bindings/Credential";
import type { CsvImport } from "./bindings/CsvImport";
import type { CsvPreview } from "./bindings/CsvPreview";
import type { Danger } from "./bindings/Danger";
import type { DbConnection } from "./bindings/DbConnection";
import type { DbDriver } from "./bindings/DbDriver";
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
import type { OAuthService } from "./bindings/OAuthService";
import type { OverwritePolicy } from "./bindings/OverwritePolicy";
import type { PasswordOptions } from "./bindings/PasswordOptions";
import type { Preferences } from "./bindings/Preferences";
import type { QueryEvent } from "./bindings/QueryEvent";
import type { QueryHistoryItem } from "./bindings/QueryHistoryItem";
import type { RowEdit } from "./bindings/RowEdit";
import type { SavedQuery } from "./bindings/SavedQuery";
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
import type { TerminalEvent } from "./bindings/TerminalEvent";
import type { TerminalSize } from "./bindings/TerminalSize";
import type { TextFile } from "./bindings/TextFile";
import type { TotpCode } from "./bindings/TotpCode";
import type { TransferInfo } from "./bindings/TransferInfo";
import type { TransferRequest } from "./bindings/TransferRequest";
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
export type TerminalSource = { type: "ssh"; hostId: string; cwd: string | null } | { type: "local"; cwd: string | null; /** Saved profile or shell; without one, the default. */ profile?: string | null };
/**
 * Output as `ArrayBuffer`, control as `TerminalEvent`. The consumer must acknowledge the bytes
 * already drawn with `terminalAck`; otherwise the core stops reading (backpressure).
 */
export const terminalOpen = (
  source: TerminalSource,
  size: TerminalSize,
  onMessage: (message: ArrayBuffer | TerminalEvent) => void,
) => invoke<OpenedTerminal>("terminal_open", { source, size, channel: channel(onMessage) });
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
