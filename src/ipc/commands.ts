/**
 * Contrato entre a interface e o núcleo. Cada função corresponde a um comando Tauri de mesmo nome
 * em snake_case, com os mesmos argumentos. Erros chegam como `AppError`.
 */
import { Channel, invoke } from "@tauri-apps/api/core";
import type { ActiveForward } from "./bindings/ActiveForward";
import type { AuthPrompt } from "./bindings/AuthPrompt";
import type { CompletionTable } from "./bindings/CompletionTable";
import type { ConnectionInfo } from "./bindings/ConnectionInfo";
import type { CsvImport } from "./bindings/CsvImport";
import type { CsvPreview } from "./bindings/CsvPreview";
import type { Danger } from "./bindings/Danger";
import type { DbConnection } from "./bindings/DbConnection";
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
import type { Preferences } from "./bindings/Preferences";
import type { QueryEvent } from "./bindings/QueryEvent";
import type { QueryHistoryItem } from "./bindings/QueryHistoryItem";
import type { RowEdit } from "./bindings/RowEdit";
import type { SavedQuery } from "./bindings/SavedQuery";
import type { Snippet } from "./bindings/Snippet";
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
import type { TransferInfo } from "./bindings/TransferInfo";
import type { TransferRequest } from "./bindings/TransferRequest";
import type { VaultStatus } from "./bindings/VaultStatus";
import type { Workspace } from "./bindings/Workspace";

/** Entidades editáveis pela interface, por tipo. */
export interface EntityMap {
  group: Group;
  host: Host;
  identity: Identity;
  dbConnection: DbConnection;
  snippet: Snippet;
  savedQuery: SavedQuery;
  forward: Forward;
  workspace: Workspace;
}
export type EditableKind = keyof EntityMap;

/** Eventos de baixo volume (Tauri `listen`). */
export interface AppEvents {
  "vault:changed": VaultStatus;
  /** Alteração vinda do sync ou de outra parte do núcleo: recarregar o tipo indicado. */
  "entities:changed": { kinds: string[] };
  "ssh:connection": ConnectionInfo;
  "ssh:host-key": { requestId: string; info: HostKeyInfo };
  "ssh:auth-prompt": { requestId: string; prompt: AuthPrompt };
  "forwards:changed": ActiveForward[];
  "sync:status": SyncStatus;
  /** Arquivo aberto em editor externo: enviado, ou alterado no servidor nesse meio-tempo. */
  "files:external-edit": { file: FileRef; status: "uploaded" | "remoteChanged" | "failed"; message: string | null };
}

function channel<T>(onMessage: (message: T) => void): Channel<T> {
  const c = new Channel<T>();
  c.onmessage = onMessage;
  return c;
}

// Cofre
export const vaultStatus = () => invoke<VaultStatus>("vault_status");
/** Devolve o kit de recuperação, exibido uma única vez. */
export const vaultCreate = (password: string) => invoke<string>("vault_create", { password });
export const vaultUnlock = (password: string) => invoke<void>("vault_unlock", { password });
export const vaultUnlockKeychain = () => invoke<void>("vault_unlock_keychain");
/** Destrava com o kit e define nova senha; devolve o novo kit. */
export const vaultRecover = (kit: string, newPassword: string) =>
  invoke<string>("vault_recover", { kit, newPassword });
export const vaultLock = () => invoke<void>("vault_lock");
export const vaultChangePassword = (current: string, next: string) =>
  invoke<void>("vault_change_password", { current, next });
export const vaultSetKeychain = (enabled: boolean) => invoke<void>("vault_set_keychain", { enabled });
/** Zera o contador de inatividade. Chamar com moderação (no máximo a cada 15 s). */
export const vaultTouch = () => invoke<void>("vault_touch");

// Entidades
export const entityList = <K extends EditableKind>(kind: K) => invoke<EntityMap[K][]>("entity_list", { kind });
/** Id vazio cria. Devolve o registro salvo. */
export const entitySave = <K extends EditableKind>(kind: K, value: EntityMap[K]) =>
  invoke<EntityMap[K]>("entity_save", { kind, value });
export const entityDelete = (kind: EditableKind, id: string) => invoke<void>("entity_delete", { kind, id });
/** Grava um segredo e devolve o id a guardar na entidade. `id` existente substitui. */
export const secretSet = (id: string | null, value: string) => invoke<string>("secret_set", { id, value });
/** Só por ação explícita do usuário. */
export const secretReveal = (id: string) => invoke<string>("secret_reveal", { id });
/** Copia sem passar pela interface e limpa a área de transferência depois. */
export const secretCopy = (id: string) => invoke<void>("secret_copy", { id });
export const secretDelete = (id: string) => invoke<void>("secret_delete", { id });
export const preferencesGet = () => invoke<Preferences>("preferences_get");
export const preferencesSet = (value: Preferences) => invoke<void>("preferences_set", { value });
export const keymapGet = () => invoke<Record<string, string>>("keymap_get");
export const keymapSet = (value: Record<string, string>) => invoke<void>("keymap_set", { value });

// SSH
export const sshConfigPreview = (path: string | null) => invoke<SshConfigEntry[]>("ssh_config_preview", { path });
/** Importa os aliases escolhidos, criando também os jump hosts necessários. */
export const sshConfigImport = (path: string | null, aliases: string[]) =>
  invoke<Host[]>("ssh_config_import", { path, aliases });
/** Hosts do WinSCP ou bancos do DBeaver; `path` nulo procura no local padrão do programa. */
export const importPreview = (source: ImportSource, path: string | null) => invoke<ImportPreview>("import_preview", { source, path });
/** Cria os escolhidos, com pastas, hosts de salto e senhas (que vão direto para o cofre). */
export const importRun = (source: ImportSource, path: string | null, ids: string[]) =>
  invoke<ImportSummary>("import_run", { source, path, ids });
export const sshConnections = () => invoke<ConnectionInfo[]>("ssh_connections");
export const sshDisconnect = (hostId: string) => invoke<void>("ssh_disconnect", { hostId });
export const sshAnswerHostKey = (requestId: string, accept: boolean) =>
  invoke<void>("ssh_answer_host_key", { requestId, accept });
/** `null` cancela a autenticação. */
export const sshAnswerPrompt = (requestId: string, answers: string[] | null) =>
  invoke<void>("ssh_answer_prompt", { requestId, answers });
/** Esquece a chave aceita, depois de o usuário conferir a troca. */
export const sshForgetHostKey = (address: string, port: number) =>
  invoke<void>("ssh_forget_host_key", { address, port });

// Terminal
export type TerminalSource = { type: "ssh"; hostId: string; cwd: string | null } | { type: "local"; cwd: string | null };
/**
 * Saída em `ArrayBuffer`, controle em `TerminalEvent`. Quem consome precisa confirmar os bytes já
 * desenhados com `terminalAck`; sem isso o núcleo para de ler (backpressure).
 */
export const terminalOpen = (
  source: TerminalSource,
  size: TerminalSize,
  onMessage: (message: ArrayBuffer | TerminalEvent) => void,
) => invoke<string>("terminal_open", { source, size, channel: channel(onMessage) });
export const terminalWrite = (id: string, data: string) => invoke<void>("terminal_write", { id, data });
export const terminalResize = (id: string, size: TerminalSize) => invoke<void>("terminal_resize", { id, size });
export const terminalAck = (id: string, bytes: number) => invoke<void>("terminal_ack", { id, bytes });
export const terminalClose = (id: string) => invoke<void>("terminal_close", { id });
export interface SnippetResult {
  hostId: string;
  exitCode: number | null;
  stdout: string;
  stderr: string;
  error: string | null;
}
/** Um resultado por host, à medida que terminam. Cancelar encerra os que ainda rodam. */
export const snippetRun = (command: string, hostIds: string[], opId: string, onResult: (r: SnippetResult) => void) =>
  invoke<void>("snippet_run", { command, hostIds, opId, channel: channel(onResult) });

// Túneis
export const forwardList = () => invoke<ActiveForward[]>("forward_list");
export const forwardStart = (forward: Forward) => invoke<ActiveForward>("forward_start", { forward });
export const forwardStop = (id: string) => invoke<void>("forward_stop", { id });

// Arquivos
/** Caminho vazio abre a pasta inicial. No Windows local, "/" lista as unidades. */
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
/** Falha com `remoteChanged` se `expected` não bater com o servidor. `null` força. */
export const fileWriteText = (target: FileRef, content: string, expected: FileVersion | null) =>
  invoke<FileVersion>("file_write_text", { target, content, expected });
export const fileEditExternal = (target: FileRef) => invoke<void>("file_edit_external", { target });
/** Resposta a `remoteChanged` da edição externa: grava por cima do que está no servidor. */
export const fileExternalOverwrite = (target: FileRef) => invoke<void>("file_external_overwrite", { target });
export const folderCompare = (source: FileRef, target: FileRef, direction: SyncDirection, opId: string) =>
  invoke<FolderChange[]>("folder_compare", { source, target, direction, opId });
export const folderApply = (source: FileRef, target: FileRef, changes: FolderChange[]) =>
  invoke<FolderOutcome>("folder_apply", { source, target, changes });

// Transferências
/** Lista completa e, depois, apenas os itens alterados (no máximo ~5 vezes por segundo). */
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

// Bancos
export const dbTest = (connection: DbConnection, password: string | null) =>
  invoke<string>("db_test", { connection, password });
/** Abre a sessão (e o túnel, se houver). Uma sessão por aba. */
export const dbOpen = (connectionId: string) => invoke<string>("db_open", { connectionId });
export const dbClose = (sessionId: string) => invoke<void>("db_close", { sessionId });
/** `path` vazio lista a raiz. */
export const dbChildren = (sessionId: string, path: string[]) =>
  invoke<DbNode[]>("db_children", { sessionId, path });
export const dbCompletion = (sessionId: string) => invoke<CompletionTable[]>("db_completion", { sessionId });
export const dbDdl = (sessionId: string, table: TableRef) => invoke<string>("db_ddl", { sessionId, table });
/** Instruções que exigem confirmação digitada. */
export const dbInspect = (sessionId: string, sql: string) => invoke<Danger[]>("db_inspect", { sessionId, sql });
/** `confirmations` traz os textos digitados, na ordem de `dbInspect`; o núcleo confere de novo. */
export const dbExecute = (
  sessionId: string,
  sql: string,
  pageSize: number,
  confirmations: string[],
  onEvent: (event: QueryEvent) => void,
) => invoke<string>("db_execute", { sessionId, sql, pageSize, confirmations, channel: channel(onEvent) });
export const dbFetchMore = (queryId: string) => invoke<void>("db_fetch_more", { queryId });
/** Cancela no servidor. */
export const dbCancel = (queryId: string) => invoke<void>("db_cancel", { queryId });
export const dbExplain = (sessionId: string, sql: string, analyze: boolean) =>
  invoke<string>("db_explain", { sessionId, sql, analyze });
export const dbPreviewEdits = (sessionId: string, table: TableRef, edits: RowEdit[]) =>
  invoke<string[]>("db_preview_edits", { sessionId, table, edits });
/** Aplica em uma transação; qualquer falha desfaz tudo. Devolve as linhas afetadas. */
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
/** Em produção exige `confirmation` igual ao nome da conexão. */
export const dbRestore = (
  connectionId: string,
  path: string,
  confirmation: string | null,
  opId: string,
  onProgress: (p: JobProgress) => void,
) => invoke<void>("db_restore", { connectionId, path, confirmation, opId, channel: channel(onProgress) });

// Sync
export const syncStatus = () => invoke<SyncStatus>("sync_status");
/** Configura ou troca de provedor. `migrate` copia os dados do provedor atual. */
export const syncConfigure = (config: SyncProviderConfig, migrate: boolean) =>
  invoke<void>("sync_configure", { config, migrate });
/** Conecta a um cofre já existente no provedor, com a senha mestra dele. */
export const syncJoin = (config: SyncProviderConfig, password: string) =>
  invoke<void>("sync_join", { config, password });
/** Abre o navegador do sistema e espera o retorno. */
export const syncOauth = (service: OAuthService) => invoke<void>("sync_oauth", { service });
export const syncOauthConfigured = () => invoke<OAuthService[]>("sync_oauth_configured");
export const syncDisable = () => invoke<void>("sync_disable");
export const syncNow = () => invoke<void>("sync_now");
export const syncSetIncludeSecrets = (enabled: boolean) => invoke<void>("sync_set_include_secrets", { enabled });
export const syncDevices = () => invoke<SyncDevice[]>("sync_devices");
export const syncRemoveDevice = (id: string) => invoke<void>("sync_remove_device", { id });
/** Gera nova chave de sync e regrava os dados; os outros dispositivos precisam entrar de novo. */
export const syncRotateKey = (password: string) => invoke<void>("sync_rotate_key", { password });
export const syncConflicts = () => invoke<SyncConflict[]>("sync_conflicts");
export const syncRestoreConflict = (id: string) => invoke<void>("sync_restore_conflict", { id });
export const syncDismissConflict = (id: string) => invoke<void>("sync_dismiss_conflict", { id });
export const backupExport = (path: string, password: string) => invoke<void>("backup_export", { path, password });
export const backupImport = (path: string, password: string) => invoke<void>("backup_import", { path, password });

// Geral
/** Cancela qualquer operação iniciada com `opId`. */
export const opCancel = (opId: string) => invoke<void>("op_cancel", { opId });
/** Falso quando esta versão foi compilada sem servidor de atualização. */
export const updatesEnabled = () => invoke<boolean>("updates_enabled");
