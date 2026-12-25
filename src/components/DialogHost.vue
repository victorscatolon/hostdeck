<script setup lang="ts">
import { computed, defineAsyncComponent, type Component } from "vue";
import { useConnections } from "@/stores/connections";
import { useUi, type DialogName } from "@/stores/ui";
import AuthPromptDialog from "@/dialogs/AuthPromptDialog.vue";
import ConfirmDialog from "@/dialogs/ConfirmDialog.vue";
import DangerDialog from "@/dialogs/DangerDialog.vue";
import HostKeyDialog from "@/dialogs/HostKeyDialog.vue";
import PromptDialog from "@/dialogs/PromptDialog.vue";

const ui = useUi();
const connections = useConnections();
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
  forward: defineAsyncComponent(() => import("@/dialogs/ForwardDialog.vue")),
  profile: defineAsyncComponent(() => import("@/dialogs/ProfileDialog.vue")),
  snippet: defineAsyncComponent(() => import("@/dialogs/SnippetDialog.vue")),
  runSnippet: defineAsyncComponent(() => import("@/dialogs/RunSnippetDialog.vue")),
  sshImport: defineAsyncComponent(() => import("@/dialogs/SshImportDialog.vue")),
  import: defineAsyncComponent(() => import("@/dialogs/ImportDialog.vue")),
  hostKeyChanged: defineAsyncComponent(() => import("@/dialogs/HostKeyChangedDialog.vue")),
  pickDatabase: defineAsyncComponent(() => import("@/dialogs/PickDatabaseDialog.vue")),
  dumpRestore: defineAsyncComponent(() => import("@/dialogs/DumpRestoreDialog.vue")),
  workspaces: defineAsyncComponent(() => import("@/dialogs/WorkspacesDialog.vue")),
  update: defineAsyncComponent(() => import("@/dialogs/UpdateDialog.vue")),
  obsidianImport: defineAsyncComponent(() => import("@/dialogs/notes/ObsidianImportDialog.vue")),
  notesExport: defineAsyncComponent(() => import("@/dialogs/notes/NotesExportDialog.vue")),
  notesPick: defineAsyncComponent(() => import("@/dialogs/notes/PickDialog.vue")),
  noteLinksUpdate: defineAsyncComponent(() => import("@/dialogs/notes/LinksUpdateDialog.vue")),
  noteHistory: defineAsyncComponent(() => import("@/dialogs/notes/HistoryDialog.vue")),
  entityNotes: defineAsyncComponent(() => import("@/dialogs/notes/EntityNotesDialog.vue")),
  notebook: defineAsyncComponent(() => import("@/dialogs/notes/NotebookDialog.vue")),
  observeSource: defineAsyncComponent(() => import("@/dialogs/observe/SourceDialog.vue")),
  observeWidget: defineAsyncComponent(() => import("@/dialogs/observe/WidgetDialog.vue")),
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
</template>
