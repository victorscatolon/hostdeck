<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import BrandIcon from "@/components/BrandIcon.vue";
import EnvBadge from "@/components/EnvBadge.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import { fileReadText } from "@/ipc/commands";
import { ENGINES } from "@/lib/engines";
import { baseName } from "@/lib/paths";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import type { DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["pickDatabase"]>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
// Databases of the same host first: it is the most likely case.
const hostId = props.file?.side.type === "remote" ? props.file.side.hostId : null;
const name = props.file ? baseName(props.file.path) : (props.sql?.name ?? "");
const options = computed(() => entities.lists.dbConnection.filter((d) => ENGINES[d.driver].sql).sort((a, b) => Number(b.hostId === hostId) - Number(a.hostId === hostId)));
// The text of a note may come from someone else: where it runs is never chosen for the user.
const chosen = ref<string>(props.sql && options.value.length > 1 ? "" : (options.value[0]?.id ?? ""));
const subtitle = (d: DbConnection) => [t(`db.driver.${d.driver}`), d.hostId && t("db.via", { host: entities.hostById.get(d.hostId)?.name ?? "" })].filter(Boolean).join(" ");
const go = (autoRun: boolean) =>
  submit(async () => {
    const content = props.file ? (await fileReadText(props.file)).content : (props.sql?.text ?? "");
    useTabs().open({ kind: "database", connectionId: chosen.value, queries: [{ title: name, sql: content, savedQueryId: null }], autoRun });
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t('runSql.title', { name })" :description="t('runSql.body')" :width="480" @close="emit('close')">
    <pre v-if="sql" tabindex="0" role="region" :aria-label="t('runSql.text')" class="selectable mb-3 max-h-44 overflow-auto whitespace-pre-wrap rounded-md border border-line bg-raised px-3 py-2 font-mono text-xs [overflow-wrap:anywhere]">{{ sql.text }}</pre>
    <UiEmpty v-if="!options.length" small :title="t('db.none')" :body="t('db.noneBody')" />
    <div v-else role="radiogroup" :aria-label="t('sidebar.databases')" class="max-h-[46vh] overflow-y-auto rounded-md border border-line">
      <label v-for="d in options" :key="d.id" class="flex items-center gap-2.5 border-b border-line px-3 py-2 last:border-0" :class="chosen === d.id && 'bg-accent-soft'">
        <input v-model="chosen" type="radio" name="db" :value="d.id" class="accent-(--accent)" />
        <BrandIcon :driver="d.driver" :size="24" />
        <span class="min-w-0 flex-1"><span class="block truncate font-medium">{{ d.name }}</span><span class="block truncate text-xs text-muted">{{ subtitle(d) }}</span></span>
        <EnvBadge :env="entities.dbEnv(d.id)" />
      </label>
    </div>
    <UiError v-if="error" class="mt-3" :error="error" inline />
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn" :disabled="busy || !chosen" @click="go(false)">{{ t("runSql.open") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !chosen" @click="go(true)">{{ t("runSql.run") }}</button>
    </template>
  </UiDialog>
</template>
