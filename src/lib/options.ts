import { computed } from "vue";
import { t } from "@/i18n";
import type { Environment } from "@/ipc/bindings/Environment";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import { useEntities } from "@/stores/entities";
import { isSsh } from "./host";
import { buildForest, flatten, scopedGroups } from "./tree";

const ENVS: Environment[] = ["none", "dev", "staging", "production"];
export const envOptions = () => computed(() => ENVS.map((value) => ({ value, label: t(`env.${value}`) })));
/** Only SSH hosts: they are the ones that serve as jump, tunnel and command target. */
export function hostOptions(exclude: () => string[] = () => []) {
  const entities = useEntities();
  return computed(() =>
    entities.lists.host
      .filter((h) => isSsh(h) && !exclude().includes(h.id))
      .map((h) => ({ value: h.id, label: `${h.name} (${h.address})` })),
  );
}
export function groupOptions(scope: () => GroupScope, exclude: () => ReadonlySet<string> = () => new Set()) {
  const entities = useEntities();
  return computed(() => [
    { value: "", label: t(scope() === "credential" ? "project.none" : "group.none") },
    ...flatten(buildForest(scopedGroups(entities.lists.group, scope()), []).roots)
      .filter((n) => !exclude().has(n.group.id))
      .map((n) => ({ value: n.group.id, label: n.path.join(" / ") })),
  ]);
}
