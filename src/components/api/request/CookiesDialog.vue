<script setup lang="ts">
import { Pencil, Plus, Trash2 } from "@lucide/vue";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import type { ApiCookie } from "@/ipc/bindings/ApiCookie";
import { apiCookieDelete, apiCookies, apiCookieSet } from "@/ipc/commands";
import { formatDate } from "@/lib/format";
import { useSubmit } from "@/lib/use-form";
import { useUi } from "@/stores/ui";

const props = defineProps<{ collectionId: string }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const cookies = ref<ApiCookie[] | null>(null);
const filter = ref("");
const rows = computed(() => (cookies.value ?? []).filter((c) => `${c.domain} ${c.name}`.toLowerCase().includes(filter.value.trim().toLowerCase())).sort((a, b) => a.domain.localeCompare(b.domain) || a.name.localeCompare(b.name)));
const read = async () => void (cookies.value = await apiCookies(props.collectionId));
const load = () => submit(read);
onMounted(load);

const form = ref<ApiCookie | null>(null);
/** A cookie is identified by name, domain and path: changing one of them would leave the old behind. */
let original: ApiCookie | null = null;
function edit(cookie: ApiCookie | null) {
  original = cookie;
  form.value = cookie ? { ...cookie } : { name: "", value: "", domain: "", path: "/", expires: null, secure: false, httpOnly: false, sameSite: null, hostOnly: true };
}
const save = () =>
  submit(async () => {
    const c = form.value!;
    const cookie = { ...c, name: c.name.trim(), domain: c.domain.trim(), path: c.path.trim() || "/" };
    await apiCookieSet(props.collectionId, cookie);
    if (original && (original.name !== cookie.name || original.domain !== cookie.domain || original.path !== cookie.path)) await apiCookieDelete(props.collectionId, original);
    form.value = null;
    await read();
  });
const remove = (cookie: ApiCookie) => submit(async () => (await apiCookieDelete(props.collectionId, cookie), await read()));
async function clear() {
  if (await ui.confirm({ title: t("api.pane.cookies.clearTitle"), body: t("common.cannotUndo"), confirmLabel: t("common.clear"), danger: true })) await submit(async () => (await apiCookieDelete(props.collectionId, null), await read()));
}
</script>
<template>
  <UiDialog :title="t('api.pane.cookies.title')" :description="t('api.pane.cookies.body')" :width="680" @close="emit('close')">
    <UiError v-if="error" class="mb-3" :error="error" inline />
    <form v-if="form" id="cookie-form" class="grid grid-cols-2 gap-3" @submit.prevent="save">
      <UiField v-slot="{ id }" :label="t('common.name')"><input :id="id" v-model="form.name" class="field font-mono text-xs" spellcheck="false" autocomplete="off" /></UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.cookies.domain')"><input :id="id" v-model="form.domain" class="field font-mono text-xs" spellcheck="false" autocomplete="off" placeholder="api.example.com" /></UiField>
      <UiField v-slot="{ id }" class="col-span-2" :label="t('api.pane.table.value')"><input :id="id" v-model="form.value" class="field font-mono text-xs" spellcheck="false" autocomplete="off" /></UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.cookies.path')"><input :id="id" v-model="form.path" class="field font-mono text-xs" spellcheck="false" autocomplete="off" /></UiField>
      <div class="flex items-end gap-4 pb-1.5"><UiCheck v-model="form.secure" label="Secure" /><UiCheck v-model="form.httpOnly" label="HttpOnly" /><UiCheck :model-value="!form.hostOnly" :label="t('api.pane.cookies.subdomains')" @update:model-value="form.hostOnly = $event !== true" /></div>
    </form>
    <template v-else>
      <div class="mb-2 flex gap-2"><input v-model="filter" type="text" class="field" :placeholder="t('api.pane.tree.filter')" :aria-label="t('api.pane.tree.filter')" spellcheck="false" /><button type="button" class="btn" @click="edit(null)"><Plus :size="13" aria-hidden="true" />{{ t("common.add") }}</button></div>
      <div class="h-[44vh] overflow-y-auto border-y border-line">
        <UiEmpty v-if="cookies && !rows.length" small :title="t(cookies.length ? 'sidebar.nothing' : 'api.pane.cookies.empty')" :body="cookies.length ? undefined : t('api.pane.cookies.emptyBody')" />
        <ul v-else>
          <li v-for="c in rows" :key="`${c.domain}\n${c.path}\n${c.name}`" class="flex items-center gap-2 border-b border-line px-2 py-1.5 text-xs">
            <div class="min-w-0 flex-1"><p class="selectable truncate font-mono"><span class="font-semibold">{{ c.name }}</span>={{ c.value }}</p><p class="truncate text-muted">{{ [c.domain + c.path, c.expires === null ? t("api.pane.cookies.session") : formatDate(c.expires), c.secure && "Secure", c.httpOnly && "HttpOnly", c.sameSite && `SameSite=${c.sameSite}`].filter(Boolean).join(" · ") }}</p></div>
            <IconButton :icon="Pencil" :size="13" :label="`${t('common.edit')} ${c.name}`" @click="edit(c)" /><IconButton :icon="Trash2" :size="13" :label="t('common.removeItem', { name: c.name })" :disabled="busy" @click="remove(c)" />
          </li>
        </ul>
      </div>
    </template>
    <template #footer>
      <template v-if="form"><button type="button" class="btn" @click="form = null">{{ t("common.back") }}</button><button type="submit" form="cookie-form" class="btn btn-primary" :disabled="busy || !form.name.trim() || !form.domain.trim()">{{ t("common.save") }}</button></template>
      <template v-else><button type="button" class="btn mr-auto" :disabled="!cookies?.length || busy" @click="clear">{{ t("api.pane.cookies.clear") }}</button><button type="button" class="btn btn-primary" @click="emit('close')">{{ t("common.close") }}</button></template>
    </template>
  </UiDialog>
</template>
