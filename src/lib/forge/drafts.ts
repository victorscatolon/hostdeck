import { computed, ref } from "vue";
import { t } from "@/i18n";
import { useUi } from "@/stores/ui";

/** Texts being written in a pane: by thread, and the new comment in "". */
export function useDrafts() {
  const ui = useUi();
  const drafts = ref<Record<string, string>>({});
  const comment = computed({ get: () => drafts.value[""] ?? "", set: (v: string) => (drafts.value[""] = v) });
  const mayLeave = async () => !Object.values(drafts.value).some((d) => d.trim()) || (await ui.confirm({ title: t("forge.detail.discard"), confirmLabel: t("forge.detail.discardConfirm"), danger: true }));
  return { drafts, comment, mayLeave };
}
