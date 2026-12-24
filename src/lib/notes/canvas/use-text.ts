import { onBeforeUnmount, ref } from "vue";
import { openNoteDoc } from "@/lib/notes/doc";

/** An open note for a view that parses the whole text. `apply` receives the text on loading and each outside change. */
export function useNoteText(id: string, apply: (body: string) => void) {
  const origin = {};
  const doc = openNoteDoc(id);
  /** Until then the body is empty for lack of a text, not because the note is empty. */
  const loaded = ref(false);
  const take = (body: string) => {
    loaded.value = true;
    apply(body);
  };
  doc.onChange(origin, take);
  if (doc.meta.value) take(doc.body.value);
  onBeforeUnmount(() => doc.release());
  return { doc, loaded, set: (body: string) => doc.set(body, origin) };
}
