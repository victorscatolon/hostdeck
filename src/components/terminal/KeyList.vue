<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import { score } from "@/lib/fuzzy";
import { credentialValues } from "@/lib/snippet";
import { buildForest, flatten, scopedGroups } from "@/lib/tree";
import { useEntities } from "@/stores/entities";
import type { TerminalDelivery } from "@/stores/tabs";

defineProps<{ disabled: boolean }>();
const emit = defineEmits<{ deliver: [item: TerminalDelivery] }>();
const { t } = useI18n();
const entities = useEntities();
const search = ref("");
const projects = computed(() => new Map(flatten(buildForest(scopedGroups(entities.lists.group, "credential"), []).roots).map((n) => [n.group.id, n.path.join(" / ")])));
const all = computed(() =>
  credentialValues(entities.lists.credential).map((v) => {
    const c = entities.credentialById.get(v.ref.credentialId)!;
    const detail = [c.groupId && projects.value.get(c.groupId), c.username].filter(Boolean).join(" · ");
    return { ...v, detail, search: [v.label, detail, c.url, ...c.tags].join(" ") };
  }),
);
const list = computed(() => all.value.filter((v) => !search.value.trim() || score(search.value, v.search) > 0));
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="p-1.5"><input v-model="search" type="text" class="field" :placeholder="t('terminal.keysSearch')" :aria-label="t('terminal.keysSearch')" /></div>
    <UiEmpty v-if="!all.length" small :title="t('terminal.keysEmpty')" :body="t('terminal.keysEmptyBody')" />
    <p v-else-if="!list.length" class="px-3 py-4 text-muted">{{ t("sidebar.nothing") }}</p>
    <ul v-else class="min-h-0 flex-1 overflow-y-auto border-t border-line">
      <li v-for="v in list" :key="v.secretId" class="border-b border-line hover:bg-hover">
        <button type="button" class="block w-full px-2.5 py-1.5 text-left focus-visible:-outline-offset-2" :disabled="disabled" :aria-label="t('terminal.pasteNamed', { name: v.label })" @click="emit('deliver', { type: 'secret', secretId: v.secretId })">
          <span class="block truncate font-medium">{{ v.label }}</span>
          <span v-if="v.detail" class="block truncate text-xs text-muted">{{ v.detail }}</span>
        </button>
      </li>
    </ul>
    <p v-if="all.length" class="border-t border-line px-2.5 py-1.5 text-xs text-muted">{{ t("terminal.keysHint") }}</p>
  </div>
</template>
