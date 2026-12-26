<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { CardNewsKind } from "@/ipc/bindings/CardNewsKind";
import { branchName } from "@/lib/boards/branch";
import { byOrder } from "@/lib/order";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";

const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const prefs = usePrefs();
const ui = useUi();
const KINDS: CardNewsKind[] = ["assigned", "mentioned", "commented", "moved", "due"];
const off = computed(() => prefs.value.boardNoticesOff);
const setKind = (kind: CardNewsKind, on: boolean) => void prefs.update({ boardNoticesOff: on ? off.value.filter((k) => k !== kind) : [...off.value, kind] }).catch(ui.fail);
const accounts = computed(() => [...entities.lists.boardAccount].sort(byOrder));
const setAccount = (a: BoardAccount, on: boolean) => void entities.save("boardAccount", { ...a, quiet: !on }).catch(ui.fail);
const example = computed(() => branchName(prefs.value.boardBranch, { key: "ABC-123", title: t("boards.settings.exampleTitle"), cardType: { id: "", name: "Task" } }));
const setBranch = (value: string) => void prefs.update({ boardBranch: value.trim() || "feature/{key}-{title}" }).catch(ui.fail);
</script>
<template>
  <UiDialog :title="t('boards.settings.title')" @close="emit('close')">
    <section class="flex flex-col gap-3">
      <h3 class="font-semibold">{{ t("boards.settings.notices") }}</h3>
      <p class="-mt-2 text-xs text-muted">{{ t("boards.settings.noticesBody") }}</p>
      <UiSwitch v-for="k in KINDS" :key="k" :model-value="!off.includes(k)" :label="t(`boards.settings.kind.${k}`)" @update:model-value="setKind(k, $event)" />
    </section>
    <section v-if="accounts.length" class="mt-6 flex flex-col gap-3">
      <h3 class="font-semibold">{{ t("boards.settings.accounts") }}</h3>
      <UiSwitch v-for="a in accounts" :key="a.id" :model-value="!a.quiet" :label="a.name" @update:model-value="setAccount(a, $event)" />
    </section>
    <section class="mt-6">
      <UiField v-slot="{ id, describedby }" :label="t('boards.settings.branch')" :hint="t('boards.settings.branchHint', { example })"><input :id="id" type="text" class="field font-mono" spellcheck="false" autocomplete="off" :value="prefs.value.boardBranch" :aria-describedby="describedby" @change="setBranch(($event.target as HTMLInputElement).value)" /></UiField>
    </section>
    <template #footer><button type="button" class="btn btn-primary" @click="emit('close')">{{ t("common.close") }}</button></template>
  </UiDialog>
</template>
