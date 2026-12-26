<script setup lang="ts">
import { computed, defineAsyncComponent, type Component } from "vue";
import type { McpAnswer } from "@/ipc/bindings/McpAnswer";
import { useConnections } from "@/stores/connections";
import { useMcp } from "@/stores/mcp";
import { useUi, type DialogName } from "@/stores/ui";
import AgentRequestDialog from "@/dialogs/AgentRequestDialog.vue";
import AuthPromptDialog from "@/dialogs/AuthPromptDialog.vue";
import ConfirmDialog from "@/dialogs/ConfirmDialog.vue";
import DangerDialog from "@/dialogs/DangerDialog.vue";
import HostKeyDialog from "@/dialogs/HostKeyDialog.vue";
import PromptDialog from "@/dialogs/PromptDialog.vue";

const ui = useUi();
const connections = useConnections();
const mcp = useMcp();
const answer = (value: McpAnswer) => mcp.question && void mcp.answer(mcp.question.id, value).catch(ui.fail);
const question = computed(() => connections.questions[0]);

const DIALOGS: Record<DialogName, Component> = {
  confirm: ConfirmDialog,
  prompt: PromptDialog,
  danger: DangerDialog,
  host: defineAsyncComponent(() => import("@/dialogs/HostDialog.vue")),
  group: defineAsyncComponent(() => import("@/dialogs/GroupDialog.vue")),
  identity: defineAsyncComponent(() => import("@/dialogs/IdentityDialog.vue")),
  credential: defineAsyncComponent(() => import("@/dialogs/CredentialDialog.vue")),
  database: defineAsyncComponent(() => import("@/dialogs/DatabaseDialog.vue")),
  desktop: defineAsyncComponent(() => import("@/dialogs/DesktopDialog.vue")),
  terminalConnection: defineAsyncComponent(() => import("@/dialogs/TerminalConnectionDialog.vue")),
  forward: defineAsyncComponent(() => import("@/dialogs/ForwardDialog.vue")),
  profile: defineAsyncComponent(() => import("@/dialogs/ProfileDialog.vue")),
  snippet: defineAsyncComponent(() => import("@/dialogs/SnippetDialog.vue")),
  runSnippet: defineAsyncComponent(() => import("@/dialogs/RunSnippetDialog.vue")),
  import: defineAsyncComponent(() => import("@/dialogs/ImportHub.vue")),
  hostKeyChanged: defineAsyncComponent(() => import("@/dialogs/HostKeyChangedDialog.vue")),
  pickDatabase: defineAsyncComponent(() => import("@/dialogs/PickDatabaseDialog.vue")),
  dumpRestore: defineAsyncComponent(() => import("@/dialogs/DumpRestoreDialog.vue")),
  workspaces: defineAsyncComponent(() => import("@/dialogs/WorkspacesDialog.vue")),
  update: defineAsyncComponent(() => import("@/dialogs/UpdateDialog.vue")),
  notesExport: defineAsyncComponent(() => import("@/dialogs/notes/NotesExportDialog.vue")),
  notesPick: defineAsyncComponent(() => import("@/dialogs/notes/PickDialog.vue")),
  noteLinksUpdate: defineAsyncComponent(() => import("@/dialogs/notes/LinksUpdateDialog.vue")),
  noteHistory: defineAsyncComponent(() => import("@/dialogs/notes/HistoryDialog.vue")),
  entityNotes: defineAsyncComponent(() => import("@/dialogs/notes/EntityNotesDialog.vue")),
  apiCollection: defineAsyncComponent(() => import("@/dialogs/api/CollectionDialog.vue")),
  apiFolder: defineAsyncComponent(() => import("@/dialogs/api/FolderDialog.vue")),
  apiEnvironments: defineAsyncComponent(() => import("@/dialogs/api/EnvironmentsDialog.vue")),
  apiImport: defineAsyncComponent(() => import("@/dialogs/api/ImportDialog.vue")),
  apiExport: defineAsyncComponent(() => import("@/dialogs/api/ExportDialog.vue")),
  apiSpec: defineAsyncComponent(() => import("@/dialogs/api/SpecDialog.vue")),
  apiScripts: defineAsyncComponent(() => import("@/components/api/request/ScriptsDialog.vue")),
  apiLink: defineAsyncComponent(() => import("@/dialogs/api/LinkDialog.vue")),
  notebook: defineAsyncComponent(() => import("@/dialogs/notes/NotebookDialog.vue")),
  forgeMerge: defineAsyncComponent(() => import("@/dialogs/forge/MergeDialog.vue")),
  forgeRenew: defineAsyncComponent(() => import("@/dialogs/forge/RenewDialog.vue")),
  forgePullNew: defineAsyncComponent(() => import("@/dialogs/forge/NewPullDialog.vue")),
  forgeIssueNew: defineAsyncComponent(() => import("@/dialogs/forge/NewIssueDialog.vue")),
  forgeAccount: defineAsyncComponent(() => import("@/dialogs/forge/AccountDialog.vue")),
  observeSource: defineAsyncComponent(() => import("@/dialogs/observe/SourceDialog.vue")),
  observeWidget: defineAsyncComponent(() => import("@/dialogs/observe/WidgetDialog.vue")),
  boardAccount: defineAsyncComponent(() => import("@/dialogs/boards/AccountDialog.vue")),
  boardPick: defineAsyncComponent(() => import("@/dialogs/boards/PickBoardsDialog.vue")),
  boardSettings: defineAsyncComponent(() => import("@/dialogs/boards/SettingsDialog.vue")),
  boardBranch: defineAsyncComponent(() => import("@/dialogs/boards/BranchDialog.vue")),
  boardMove: defineAsyncComponent(() => import("@/dialogs/boards/MoveDialog.vue")),
  boardCardNew: defineAsyncComponent(() => import("@/dialogs/boards/NewCardDialog.vue")),
  dashboardNew: defineAsyncComponent(() => import("@/dialogs/observe/NewDashboardDialog.vue")),
  dashboardEdit: defineAsyncComponent(() => import("@/dialogs/observe/DashboardDialog.vue")),
};
</script>
<template>
  <component :is="DIALOGS[d.name]" v-for="d in ui.dialogs" :key="d.id" v-bind="d.props" @close="ui.close(d.id)" />
  <template v-if="question">
    <HostKeyDialog v-if="question.type === 'hostKey'" :key="question.requestId" :info="question.info" @answer="connections.answerKey(question.requestId, $event)" />
    <AuthPromptDialog v-else :key="question.requestId" :prompt="question.prompt" @answer="connections.answerPrompt(question.requestId, $event)" />
  </template>
  <!-- After the ones above: allowing something may be what makes a host ask for its key. -->
  <AgentRequestDialog v-else-if="mcp.question" :key="mcp.question.id" :request="mcp.question" :more="(mcp.status?.pending.length ?? 1) - 1" @answer="answer" />
</template>
