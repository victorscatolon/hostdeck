<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import RunMark from "@/components/forge/RunMark.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import { isMoving, numberOf } from "@/lib/forge/pulls";
import type { DialogMap } from "@/stores/ui";

/** The merge is always confirmed here, with where it goes and what is behind it. */
const props = defineProps<DialogMap["forgeMerge"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const pull = computed(() => props.detail.summary);
/** Something is still missing: it can only be left for later. */
const later = props.detail.blockers.length > 0;
const running = !later && props.autoMerge && isMoving(pull.value.pipeline);
const wait = ref(later || running);
const { squashRule } = props.detail;
const squash = ref(squashRule === "always" || (squashRule === "optional" && props.detail.squash));
const removeBranch = ref(props.detail.removeBranch);

let answered = false;
function answer(go: boolean) {
  if (answered) return;
  answered = true;
  props.resolve(go ? { type: "merge", headSha: pull.value.headSha, squash: squash.value, removeBranch: removeBranch.value, whenReady: wait.value } : null);
  emit("close");
}
</script>
<template>
  <UiDialog :title="t('forge.merge.title', { number: numberOf(kind, pull.reference.number) })" :description="pull.title" @close="answer(false)">
    <form id="forge-merge" class="flex flex-col gap-4" @submit.prevent="answer(true)">
      <dl class="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5">
        <dt class="text-muted">{{ t("forge.merge.into") }}</dt>
        <dd class="min-w-0 [overflow-wrap:anywhere]"><span class="font-mono">{{ pull.targetBranch }}</span> <span class="text-muted">({{ pull.reference.project }})</span></dd>
        <dt class="text-muted">{{ t("forge.merge.approvals") }}</dt>
        <dd>{{ detail.approvalsLeft ? t("forge.detail.approvalsLeft", { n: detail.approvalsLeft }, detail.approvalsLeft) : detail.approvedBy.length ? detail.approvedBy.map((u) => u.name || u.username).join(", ") : t("forge.merge.noApprovals") }}</dd>
        <dt class="text-muted">{{ t("forge.detail.pipeline") }}</dt>
        <dd><RunMark v-if="pull.pipeline" :state="pull.pipeline" text /><template v-else>{{ t("forge.merge.noPipeline") }}</template></dd>
      </dl>
      <p v-if="later" class="rounded-md bg-hover px-3 py-2">{{ t("forge.merge.later", { why: detail.blockers.map((b) => t(`forge.blocker.${b}`)).join(", ") }) }}</p>
      <div class="flex flex-col items-start gap-2">
        <UiCheck v-if="running" v-model="wait" :label="t('forge.merge.wait')" />
        <UiCheck v-if="squashRule !== 'never'" v-model="squash" :disabled="squashRule === 'always'" :label="t(squashRule === 'always' ? 'forge.merge.squashAlways' : 'forge.merge.squash')" />
        <!-- GitHub only deletes it now, or always, by a setting of the repository. -->
        <UiCheck v-if="!wait || kind !== 'github'" v-model="removeBranch" :label="t('forge.merge.removeBranch', { branch: pull.sourceBranch })" />
      </div>
    </form>
    <template #footer>
      <span class="flex-1" />
      <button type="button" class="btn" @click="answer(false)">{{ t("common.cancel") }}</button>
      <button type="submit" form="forge-merge" class="btn btn-primary">{{ t(wait ? "forge.merge.schedule" : "forge.merge.now") }}</button>
    </template>
  </UiDialog>
</template>
