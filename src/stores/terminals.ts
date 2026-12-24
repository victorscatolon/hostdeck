/** What is known about the open terminals, for the tabs and the terminal screen. */
import { defineStore } from "pinia";
import { computed, reactive, ref } from "vue";
import type { LocalShell } from "@/ipc/bindings/LocalShell";
import type { TerminalProfile } from "@/ipc/bindings/TerminalProfile";
import { terminalShells } from "@/ipc/commands";
import { baseName } from "@/lib/paths";
import { usePrefs } from "@/stores/prefs";

export interface LiveTerminal {
  shell: LocalShell | null;
  cwd: string | null;
  branch: string | null;
  /** Command that is running. */
  running: string | null;
  /** A long command ended while nobody was looking. */
  attention: "ok" | "failed" | null;
}

export const useTerminals = defineStore("terminals", () => {
  const live = reactive(new Map<string, LiveTerminal>());
  /** Tabs where typing goes to every terminal. */
  const synced = reactive(new Set<string>());
  const shells = ref<LocalShell[] | null>(null);
  const prefs = usePrefs();
  const profiles = computed(() => prefs.value.terminalProfiles);

  function update(leafId: string, patch: Partial<LiveTerminal>) {
    const now = live.get(leafId) ?? { shell: null, cwd: null, branch: null, running: null, attention: null };
    live.set(leafId, { ...now, ...patch });
  }
  const forget = (leafId: string) => live.delete(leafId);
  const loadShells = async () => (shells.value = await terminalShells());

  /** Name of a profile or shell; `null` when it is the default or is not on this computer. */
  const nameOf = (id: string | null) =>
    profiles.value.find((p) => p.id === id)?.name ?? shells.value?.find((s) => s.id === id)?.name ?? null;
  const titleOf = (leafId: string) => {
    const cwd = live.get(leafId)?.cwd;
    return cwd ? baseName(cwd.replace(/[\\/]+$/, "")) || cwd : null;
  };

  const saveProfiles = (list: TerminalProfile[]) => prefs.update({ terminalProfiles: list });
  const saveProfile = (p: TerminalProfile) =>
    saveProfiles(p.id ? profiles.value.map((x) => (x.id === p.id ? p : x)) : [...profiles.value, { ...p, id: crypto.randomUUID() }]);
  async function removeProfile(id: string) {
    await prefs.update({
      terminalProfiles: profiles.value.filter((p) => p.id !== id),
      ...(prefs.value.terminalDefault === id && { terminalDefault: "" }),
    });
  }

  return { live, synced, shells, profiles, update, forget, loadShells, nameOf, titleOf, saveProfile, removeProfile };
});
