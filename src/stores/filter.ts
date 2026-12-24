import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { score } from "@/lib/fuzzy";
import { useEntities } from "./entities";

/** Busca e filtros valem ao mesmo tempo para a barra lateral e para o deck. */
export const useFilter = defineStore("filter", () => {
  const text = ref("");
  const tags = ref<string[]>([]);
  const favorites = ref(false);
  const active = computed(() => text.value.trim() !== "" || tags.value.length > 0 || favorites.value);

  const entities = useEntities();
  const passes = (item: { tags: string[]; favorite: boolean }, haystack: string) =>
    (!favorites.value || item.favorite) &&
    tags.value.every((x) => item.tags.includes(x)) &&
    (text.value.trim() === "" || score(text.value, haystack) > 0);

  const hosts = computed(() =>
    entities.lists.host.filter((h) => passes(h, [h.name, h.address, entities.userOf(h), ...h.tags].join(" "))),
  );
  const databases = computed(() =>
    entities.lists.dbConnection.filter((d) => {
      const host = d.hostId ? entities.hostById.get(d.hostId)?.name : "";
      return passes(d, [d.name, d.database, d.driver, d.address, host, ...d.tags].join(" "));
    }),
  );
  function toggleTag(tag: string) {
    tags.value = tags.value.includes(tag) ? tags.value.filter((x) => x !== tag) : [...tags.value, tag];
  }
  function clear() {
    text.value = "";
    tags.value = [];
    favorites.value = false;
  }
  return { text, tags, favorites, active, hosts, databases, toggleTag, clear };
});
