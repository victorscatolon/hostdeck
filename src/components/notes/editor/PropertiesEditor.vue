<script setup lang="ts">
import { AtSign, Calendar, CalendarClock, Hash, List, Plus, SquareCheck, Tags, TextAlignStart, Trash2, X } from "@lucide/vue";
import { computed, nextTick, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { NoteProperty } from "@/ipc/bindings/NoteProperty";
import { notesProperties, notesPropertyValues, notesTags } from "@/ipc/commands";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { convertValue, innerYaml, Properties, PROPERTY_KINDS, type Property, type PropertyKind, type PropertyValue } from "@/lib/notes/markdown/properties";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import PropertyText from "./PropertyText.vue";

/** Properties of the note as a form. Every change goes to the YAML in the text. */
const props = defineProps<{
  /** With the `---` lines. */
  source: string;
  valid: boolean;
  /** The YAML is on the screen below. */
  asText: boolean;
}>();
const emit = defineEmits<{ edit: [change: (p: Properties) => boolean]; source: [on: boolean]; leave: [] }>();
const { t } = useI18n();
const { notebookId } = useNoteContext();
const notes = useNotes();
const ui = useUi();
const root = ref<HTMLElement | null>(null);
const notebook = computed(() => notes.notebooks.find((n) => n.id === notebookId));
const list = computed(() => (props.valid && !props.asText ? (Properties.parse(innerYaml(props.source))?.list(notebook.value?.propertyTypes) ?? []) : []));
const known = shallowRef<NoteProperty[]>([]);
const suggestions = shallowRef<string[]>([]);
const names = computed(() => known.value.map((k) => k.name).filter((n) => !list.value.some((p) => p.name === n)));
const ICONS = { text: TextAlignStart, list: List, number: Hash, checkbox: SquareCheck, date: Calendar, datetime: CalendarClock, tags: Tags };
const uid = crypto.randomUUID();

const set = (name: string, value: PropertyValue) => emit("edit", (p) => p.set(name, value));
async function setKind(p: Property, kind: PropertyKind) {
  const book = notebook.value;
  if (book && book.propertyTypes[p.name] !== kind) {
    try {
      await notes.saveNotebook({ ...book, propertyTypes: { ...book.propertyTypes, [p.name]: kind } });
    } catch (e) {
      return ui.fail(e);
    }
  }
  const value = convertValue(p.value, kind);
  if (JSON.stringify(value) !== JSON.stringify(p.value)) set(p.name, value);
}
const menu = (p: Property): MenuItem[] => [
  ...(p.complex ? [] : PROPERTY_KINDS.map((k) => ({ label: t(`notes.editor.props.kind.${k}`), checked: k === p.kind, run: () => void setKind(p, k) }))),
  ...(p.complex ? [] : [{ separator: true }]),
  { label: t("notes.editor.props.remove"), icon: Trash2, danger: true, run: () => emit("edit", (x) => x.remove(p.name)) },
];

function rename(p: Property, e: Event) {
  const field = e.target as HTMLInputElement;
  const to = field.value.trim();
  if (to === p.name) return;
  if (!to || list.value.some((x) => x.name === to)) {
    if (to) ui.toast("error", t("notes.editor.props.duplicate", { name: to }));
    field.value = p.name;
    return;
  }
  emit("edit", (x) => x.rename(p.name, to));
}
function setText(p: Property, e: Event) {
  const { value } = e.target as HTMLInputElement;
  if (p.kind === "number") {
    const n = Number(value);
    // More digits than a number holds stay as text, instead of rounded.
    const exact = Number.isInteger(n) && !Number.isSafeInteger(n) ? value.trim() : n;
    set(p.name, value.trim() === "" || !Number.isFinite(n) ? null : exact);
  } else set(p.name, value || null);
}
const itemsOf = (p: Property) => (Array.isArray(p.value) ? p.value : []);
function addItem(p: Property, e: Event) {
  const field = e.target as HTMLInputElement;
  const text = field.value.trim().replace(p.kind === "tags" ? /^#/ : /^$/, "");
  field.value = "";
  if (text && !itemsOf(p).includes(text)) set(p.name, [...itemsOf(p), text]);
}
function onItemKey(p: Property, e: KeyboardEvent) {
  const field = e.target as HTMLInputElement;
  if ((e.key === "Enter" || (e.key === "," && p.kind === "tags")) && field.value.trim()) {
    e.preventDefault();
    e.stopPropagation();
    addItem(p, e);
  } else if (e.key === "Backspace" && !field.value && itemsOf(p).length) set(p.name, itemsOf(p).slice(0, -1));
}
async function suggest(p: Property) {
  try {
    suggestions.value = p.kind === "tags" ? (await notesTags(notebookId)).map((x) => x.name) : await notesPropertyValues(notebookId, p.name);
  } catch {
    suggestions.value = [];
  }
}

const adding = ref(false);
const draft = ref("");
async function startAdding() {
  adding.value = true;
  draft.value = "";
  await nextTick();
  root.value?.querySelector<HTMLInputElement>("[data-new]")?.focus();
  known.value = await notesProperties(notebookId).catch(() => []);
}
function add() {
  const name = draft.value.trim();
  adding.value = false;
  if (!name) return;
  if (list.value.some((p) => p.name === name)) return void ui.toast("error", t("notes.editor.props.duplicate", { name }));
  const declared = known.value.find((k) => k.name === name)?.kind ?? (/^tags$/i.test(name) ? "tags" : "text");
  const empty = declared === "tags" || declared === "list" ? [] : declared === "checkbox" ? false : null;
  emit("edit", (p) => p.set(name, empty));
  void nextTick(() => setTimeout(() => [...(root.value?.querySelectorAll<HTMLElement>("[data-row]") ?? [])].at(-1)?.querySelector<HTMLElement>("[data-value]")?.focus(), 30));
}
// `add` runs again when the field disappears.
const onBlur = () => adding.value && add();

/** The commit is on `change`; Enter and Escape leave the field like in the rest of the app. */
function onKey(e: KeyboardEvent) {
  const field = e.target as HTMLInputElement;
  if (e.key === "Escape") {
    e.preventDefault();
    emit("leave");
  } else if (e.key === "Enter" && field.tagName === "INPUT" && !field.dataset.new) {
    e.preventDefault();
    const fields = [...root.value!.querySelectorAll<HTMLElement>("[data-value]")];
    const next = fields[fields.indexOf(field) + 1] as HTMLElement | undefined;
    if (next) next.focus();
    else emit("leave");
  }
}
watch(() => props.source, () => (suggestions.value = []));
const isLink = (p: Property) => typeof p.value === "string" && /^(\[\[.+\]\]|https?:\/\/\S+)$/.test(p.value);
</script>
<template>
  <section v-if="asText" class="md-props-bar" :aria-label="t('notes.editor.props.title')">
    <span class="flex-1" :class="!valid && 'text-danger'">{{ valid ? t("notes.editor.props.title") : t("notes.editor.props.invalid") }}</span>
    <button v-if="valid" type="button" class="btn btn-quiet h-6! text-xs" @click="emit('source', false)">{{ t("notes.editor.props.form") }}</button>
  </section>
  <section v-else ref="root" class="md-props" :aria-label="t('notes.editor.props.title')" @keydown="onKey">
    <div v-for="p in list" :key="p.name" class="md-props-row" data-row>
      <UiMenu :items="menu(p)"><IconButton class="size-[24px]!" :icon="ICONS[p.kind]" :size="13" :label="t('notes.editor.props.menu', { name: p.name })" /></UiMenu>
      <input class="md-props-name" :value="p.name" :aria-label="t('notes.editor.props.name')" spellcheck="false" @change="rename(p, $event)" />
      <div class="md-props-value">
        <span v-if="p.complex" class="flex min-w-0 flex-1 items-center gap-2"><code class="truncate text-xs text-muted">{{ p.value }}</code><button type="button" data-value class="btn btn-quiet h-6! text-xs" :title="t('notes.editor.props.complex')" @click="emit('source', true)">{{ t("notes.editor.props.source") }}</button></span>
        <input v-else-if="p.kind === 'checkbox'" data-value type="checkbox" class="md-check" :checked="p.value === true" :aria-label="t('notes.editor.props.value', { name: p.name })" @change="set(p.name, ($event.target as HTMLInputElement).checked)" />
        <template v-else-if="p.kind === 'list' || p.kind === 'tags'">
          <span v-for="(v, i) in itemsOf(p)" :key="i" class="md-pill inline-flex items-center gap-0.5 pr-0!">
            <span v-if="p.kind === 'tags'">#{{ v }}</span><PropertyText v-else :text="v" />
            <button type="button" class="grid size-[18px] place-items-center rounded-sm text-muted hover:text-text" :aria-label="t('common.removeItem', { name: v })" @click="set(p.name, itemsOf(p).filter((_, j) => j !== i))"><X :size="11" aria-hidden="true" /></button>
          </span>
          <input data-value class="md-props-input" :list="`${uid}-values`" :aria-label="t('notes.editor.props.newItem', { name: p.name })" @focus="suggest(p)" @keydown="onItemKey(p, $event)" @change="addItem(p, $event)" />
        </template>
        <input v-else-if="p.kind === 'date' || p.kind === 'datetime'" data-value :type="p.kind === 'date' ? 'date' : 'datetime-local'" class="md-props-input" :value="p.kind === 'datetime' ? String(p.value ?? '').replace(' ', 'T') : p.value" :aria-label="t('notes.editor.props.value', { name: p.name })" @change="setText(p, $event)" />
        <template v-else>
          <input data-value class="md-props-input" :inputmode="p.kind === 'number' ? 'decimal' : undefined" :value="p.text" :list="p.kind === 'text' ? `${uid}-values` : undefined" :aria-label="t('notes.editor.props.value', { name: p.name })" @focus="p.kind === 'text' && suggest(p)" @change="setText(p, $event)" />
          <span v-if="isLink(p)" class="shrink-0 text-xs"><PropertyText :text="String(p.value)" /></span>
        </template>
      </div>
    </div>
    <datalist :id="`${uid}-values`"><option v-for="s in suggestions.slice(0, 200)" :key="s" :value="s" /></datalist>
    <div class="md-props-row">
      <template v-if="adding">
        <AtSign :size="13" class="mx-1.5 text-faint" aria-hidden="true" />
        <input v-model="draft" data-new class="md-props-name" :list="`${uid}-names`" :placeholder="t('notes.editor.props.name')" :aria-label="t('notes.editor.props.name')" @keydown.enter.prevent.stop="add" @keydown.escape.prevent.stop="adding = false" @blur="onBlur" />
        <datalist :id="`${uid}-names`"><option v-for="n in names" :key="n" :value="n" /></datalist>
      </template>
      <template v-else>
        <button type="button" class="btn btn-quiet h-6! px-1.5! text-xs text-muted" @click="startAdding"><Plus :size="13" aria-hidden="true" />{{ t("notes.editor.props.add") }}</button>
        <span class="flex-1" /><button type="button" class="btn btn-quiet h-6! text-xs text-muted" @click="emit('source', true)">{{ t("notes.editor.props.source") }}</button>
      </template>
    </div>
  </section>
</template>
