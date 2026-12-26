<script setup lang="ts">
import { abandon, open, save, shownPath } from "@/lib/dialog";
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import { baseName } from "@/lib/paths";
import EnvBadge from "@/components/EnvBadge.vue";
import JobStatus from "@/components/JobStatus.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import { dbDump, dbRestore } from "@/ipc/commands";
import { useJob } from "@/lib/use-job";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["dumpRestore"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, progress, done, run, cancel } = useJob();
const env = computed(() => useEntities().dbEnv(props.connection.id));
const file = ref(props.path ?? "");
const typed = ref("");
const restoring = props.mode === "restore";
const needsName = computed(() => restoring && env.value === "production");
const ready = computed(() => file.value !== "" && (!needsName.value || typed.value === props.connection.name));
const filters = [{ name: "SQL", extensions: ["sql"] }];
async function pick() {
  const stamp = new Date().toISOString().slice(0, 16).replace(/[-:]/g, "").replace("T", "-");
  const path = restoring
    ? await open({ multiple: false, filters: [...filters, { name: "*", extensions: ["*"] }] })
    : await save({ defaultPath: `${props.connection.name.replace(/[^\p{L}\p{N}_-]+/gu, "_")}-${stamp}.sql`, filters });
  if (!path) return;
  giveUp();
  file.value = path;
}
const giveUp = () => !restoring && file.value && void abandon(file.value);
onBeforeUnmount(giveUp);
async function go() {
  const { connection } = props;
  await run((op, onProgress) =>
    restoring ? dbRestore(connection.id, file.value, needsName.value ? typed.value : null, op, onProgress) : dbDump(connection.id, file.value, op, onProgress),
  );
  if (!done.value) return;
  ui.ok(t(restoring ? "dump.restored" : "dump.dumped", { name: connection.name }), shownPath(file.value));
  emit("close");
}
</script>
<template>
  <UiDialog :title="t(restoring ? 'dump.restoreTitle' : 'dump.dumpTitle', { name: connection.name })" :description="t(restoring ? 'dump.restoreBody' : 'dump.dumpBody')" :width="520" :tone="env === 'production' && restoring ? 'prod' : undefined" :strict="busy" @close="emit('close')">
    <p v-if="env !== 'none'" class="mb-3 flex items-center gap-2"><EnvBadge :env="env" /><span class="font-semibold">{{ connection.name }}</span></p>
    <form id="dump-form" class="flex flex-col gap-3" @submit.prevent="ready && go()">
      <UiField v-slot="{ id }" :label="t(restoring ? 'dump.source' : 'dump.target')">
        <div class="flex gap-2">
          <input :id="id" :value="shownPath(file) ?? baseName(file)" type="text" readonly class="field font-mono text-xs" />
          <button type="button" class="btn" :disabled="busy" @click="pick">{{ t("common.browse") }}</button>
        </div>
      </UiField>
      <UiField v-if="needsName" v-slot="{ id }" :label="t('confirm.typeToConfirm', { text: connection.name })">
        <input :id="id" v-model="typed" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :disabled="busy" />
      </UiField>
      <JobStatus v-if="busy" :progress="progress" :label="t(restoring ? 'dump.restoring' : 'dump.dumping')" />
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="busy ? cancel() : emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="dump-form" class="btn" :class="restoring ? 'btn-danger' : 'btn-primary'" :disabled="busy || !ready">{{ t(restoring ? "dump.restore" : "dump.dump") }}</button>
    </template>
  </UiDialog>
</template>
