<script setup lang="ts">
import { Copy, Network, Pencil, Play, Plus, Square, Trash2 } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { Forward } from "@/ipc/bindings/Forward";
import { copyText } from "@/lib/clipboard";
import { newForward } from "@/lib/defaults";
import { formatBytes, formatNumber } from "@/lib/format";
import { useEntities } from "@/stores/entities";
import { useForwards } from "@/stores/forwards";
import { useUi } from "@/stores/ui";
const { t } = useI18n();
const entities = useEntities();
const forwards = useForwards();
const ui = useUi();
/** Tunnels opened by the core (for databases, for example) have no record: they only appear while active. */
const automatic = computed(() => forwards.active.filter((f) => !entities.lists.forward.some((x) => x.id === f.id)));
const rows = computed(() => [
  ...entities.lists.forward.map((f) => ({ id: f.id, saved: f, live: forwards.byId.get(f.id), name: f.name, hostId: f.hostId, kind: f.kind, bind: `${f.bindAddress}:${f.bindPort || t("tunnel.anyPort")}`, target: f.kind === "dynamic" ? null : `${f.targetAddress}:${f.targetPort}` })),
  ...automatic.value.map((f) => ({ id: f.id, saved: null, live: f, name: f.name, hostId: f.hostId, kind: f.kind, bind: "", target: f.target })),
]);
const bindOf = (r: (typeof rows.value)[number]) => (r.live ? `${r.live.bindAddress}:${r.live.bindPort}` : r.bind);
async function remove(f: Forward) {
  if (!(await ui.confirm({ title: t("tunnel.deleteTitle", { name: f.name }), body: t("common.cannotUndo"), confirmLabel: t("common.delete"), danger: true }))) return;
  if (forwards.byId.has(f.id)) await forwards.stop(f.id);
  await entities.remove("forward", f.id);
}
</script>
<template>
  <ViewPage :title="t('nav.tunnels')" :body="t('tunnel.body')" :empty="entities.loaded && !rows.length">
    <template #actions><button type="button" class="btn btn-primary" @click="ui.open('forward', { value: newForward() })"><Plus :size="14" aria-hidden="true" />{{ t("tunnel.new") }}</button></template>
    <template #empty>
      <UiEmpty fill :icon="Network" :title="t('tunnel.empty')" :body="t('tunnel.emptyBody')"><button type="button" class="btn btn-primary" @click="ui.open('forward', { value: newForward() })"><Plus :size="14" aria-hidden="true" />{{ t("tunnel.new") }}</button></UiEmpty>
    </template>
    <ul class="-mt-2">
      <li v-for="r in rows" :key="r.id" class="grid items-center gap-4 max-md:gap-1.5 md:grid-cols-[minmax(0,1.1fr)_minmax(0,1.6fr)_140px_164px] border-b border-line py-2.5">
        <div class="min-w-0">
          <p class="flex items-center gap-2"><span class="size-2 shrink-0 rounded-full" :class="r.live ? (r.live.error ? 'bg-danger' : 'bg-accent') : 'border-[1.5px] border-edge'" /><span class="truncate font-semibold">{{ r.name }}</span><EnvBadge :env="entities.hostEnv(r.hostId)" /></p>
          <p class="truncate pl-4 text-xs text-muted">{{ t(`tunnel.kind.${r.kind}`) }} · {{ entities.hostById.get(r.hostId)?.name ?? t("host.missing") }}<template v-if="!r.saved"> · {{ t("tunnel.automatic") }}</template></p>
        </div>
        <div class="min-w-0 font-mono text-xs max-md:pl-4">
          <p class="flex items-center gap-1"><span class="truncate">{{ bindOf(r) }}</span><IconButton v-if="r.live" class="size-5!" :icon="Copy" :size="12" :label="t('tunnel.copyAddress')" @click="copyText(bindOf(r))" /></p>
          <p class="truncate text-muted">{{ r.target ? `→ ${r.target}` : "SOCKS5" }}</p>
        </div>
        <div class="text-xs tabular-nums text-muted max-md:pl-4" role="status">
          <template v-if="r.live && !r.live.error"><p>{{ t("tunnel.connections", { n: formatNumber(r.live.connections) }, r.live.connections) }}</p><p>↓ {{ formatBytes(r.live.bytesIn) }} ↑ {{ formatBytes(r.live.bytesOut) }}</p></template>
          <p v-else-if="r.live?.error" class="max-w-60 text-danger">{{ r.live.error }}</p>
          <p v-else>{{ t("tunnel.stopped") }}</p>
        </div>
        <div class="flex items-center justify-end gap-0.5">
          <button v-if="r.live" type="button" class="btn mr-1" @click="forwards.stop(r.id).catch(ui.fail)"><Square :size="12" aria-hidden="true" />{{ t("tunnel.stop") }}</button>
          <button v-else-if="r.saved" type="button" class="btn mr-1" :disabled="forwards.starting.has(r.id)" @click="forwards.start(r.saved).catch(ui.fail)"><UiSpinner v-if="forwards.starting.has(r.id)" :size="12" /><Play v-else :size="12" aria-hidden="true" />{{ t("tunnel.start") }}</button>
          <template v-if="r.saved"><IconButton :icon="Pencil" :size="14" :label="t('common.edit')" :disabled="!!r.live" @click="ui.open('forward', { value: r.saved })" /><IconButton :icon="Trash2" :size="14" :label="t('common.delete')" @click="remove(r.saved)" /></template>
        </div>
      </li>
    </ul>
  </ViewPage>
</template>
