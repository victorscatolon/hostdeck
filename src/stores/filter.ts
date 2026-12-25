import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { score } from "@/lib/fuzzy";
import { remoteAddress, remoteItems } from "@/lib/remote";
import { useApi } from "./api";
import { useEntities } from "./entities";

/** Search and filters apply to the sidebar and the deck at the same time. */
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
  const remotes = computed(() =>
    remoteItems(entities.lists.remoteDesktop, entities.lists.terminalConnection).filter((r) => {
      const { value } = r;
      const host = value.hostId ? entities.hostById.get(value.hostId)?.name : "";
      return passes(value, [r.name, r.kind === "desktop" ? r.value.protocol : r.value.kind, remoteAddress(r), host, ...value.tags].join(" "));
    }),
  );
  const api = useApi();
  const collections = computed(() => api.collections.filter((c) => passes({ tags: [], favorite: c.favorite }, [c.name, api.hostOf(c.id)?.name, c.link?.path].join(" "))));
  function toggleTag(tag: string) {
    tags.value = tags.value.includes(tag) ? tags.value.filter((x) => x !== tag) : [...tags.value, tag];
  }
  function clear() {
    text.value = "";
    tags.value = [];
    favorites.value = false;
  }
  return { text, tags, favorites, active, hosts, databases, remotes, collections, toggleTag, clear };
});
