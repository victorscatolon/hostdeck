<script setup lang="ts">
import { Check, Ellipsis, GitMerge } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { MenuItem } from "@/components/ui/types";
import type { ForgeCapabilities } from "@/ipc/bindings/ForgeCapabilities";
import type { ForgeKind } from "@/ipc/bindings/ForgeKind";
import type { PullAction } from "@/ipc/bindings/PullAction";
import type { PullDetail } from "@/ipc/bindings/PullDetail";
import { mergeKind, numberOf } from "@/lib/forge/pulls";
import { useSubmit } from "@/lib/use-form";
import { useUi } from "@/stores/ui";
import ActionError from "./ActionError.vue";

/** What can be done to the pull as a whole. `act` only ends after it was read again. */
const props = defineProps<{ kind: ForgeKind; able: ForgeCapabilities | null; detail: PullDetail; act: (action: PullAction, password?: string) => Promise<void> }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const pull = computed(() => props.detail.summary);
const open = computed(() => pull.value.state === "open");
const merging = computed(() => mergeKind(props.detail, !!props.able?.autoMerge));
const run = (action: PullAction, password?: string) => void submit(() => props.act(action, password));

const approve = () =>
  void submit(async () => {
    // The commit that is on the screen now, even if the password takes a while.
    const { headSha } = pull.value;
    const password = props.detail.passwordToApprove ? await ui.prompt({ title: t("forge.act.password"), label: t("forge.act.passwordLabel"), hint: t("forge.act.passwordHint"), password: true, confirmLabel: t("forge.act.approve") }) : undefined;
    if (password !== null) await props.act({ type: "approve", headSha }, password);
  });
const merge = () =>
  void submit(async () => {
    const action = await new Promise<PullAction | null>((resolve) => ui.open("forgeMerge", { kind: props.kind, detail: props.detail, autoMerge: !!props.able?.autoMerge, resolve }));
    if (action) await props.act(action);
  });
const requestChanges = () =>
  void submit(async () => {
    const body = await ui.prompt({ title: t("forge.act.changesTitle"), label: t("forge.act.changesLabel"), confirmLabel: t("forge.act.requestChanges") });
    if (body !== null) await props.act({ type: "requestChanges", body });
  });
const close = () =>
  void submit(async () => {
    const number = numberOf(props.kind, pull.value.reference.number);
    if (await ui.confirm({ title: t("forge.act.closeTitle", { number }), body: t("forge.act.closeBody"), confirmLabel: t("forge.act.close"), danger: true })) await props.act({ type: "setOpen", open: false });
  });
const more = computed<MenuItem[]>(() => {
  if (pull.value.state === "merged") return [];
  if (!open.value) return [{ label: t("forge.act.reopen"), run: () => run({ type: "setOpen", open: true }) }];
  const review = pull.value.myReview;
  return [
    ...(props.able?.requestChanges && review && review !== "changesRequested" ? [{ label: t("forge.act.requestChanges"), run: requestChanges }] : []),
    ...(props.detail.iApproved ? [{ label: t("forge.act.unapprove"), run: () => run({ type: "unapprove" }) }] : []),
    { label: t(pull.value.draft ? "forge.act.ready" : "forge.act.draft"), run: () => run({ type: "setDraft", draft: !pull.value.draft }) },
    { separator: true },
    { label: t("forge.act.close"), danger: true, run: close },
  ];
});
</script>
<template>
  <div class="flex flex-col gap-2">
    <div class="flex flex-wrap items-center gap-2">
      <button v-if="open && detail.canApprove && !detail.iApproved" type="button" class="btn" :disabled="busy" @click="approve"><Check :size="14" aria-hidden="true" />{{ t("forge.act.approve") }}</button>
      <template v-if="open && detail.autoMerge">
        <span class="text-xs text-muted">{{ t("forge.act.scheduled") }}</span>
        <button type="button" class="btn" :disabled="busy" @click="run({ type: 'cancelAutoMerge' })">{{ t("forge.act.cancelAutoMerge") }}</button>
      </template>
      <button v-else-if="merging" type="button" class="btn" :class="merging === 'now' && 'btn-primary'" :disabled="busy" @click="merge"><GitMerge :size="14" aria-hidden="true" />{{ t(merging === "now" ? "forge.act.merge" : "forge.act.mergeLater") }}</button>
      <UiMenu v-if="more.length" :items="more"><IconButton :icon="Ellipsis" :size="14" :label="t('forge.act.more')" :disabled="busy" /></UiMenu>
      <UiSpinner v-if="busy" :size="14" />
    </div>
    <ActionError v-if="error" :error="error" />
  </div>
</template>
