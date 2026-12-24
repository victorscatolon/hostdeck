import { defineStore } from "pinia";
import { computed, ref } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { VaultStatus } from "@/ipc/bindings/VaultStatus";
import * as ipc from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { flushNoteDocs } from "@/lib/notes/doc";

export const useVault = defineStore("vault", () => {
  const status = ref<VaultStatus | null>(null);
  const loadError = ref<AppError | null>(null);
  /** Newly generated kit: keeps the vault screen until the user confirms having stored it. */
  const pendingKit = ref<string | null>(null);
  const ready = computed(() => status.value?.state === "unlocked" && pendingKit.value === null);

  async function refresh() {
    try {
      status.value = await ipc.vaultStatus();
      loadError.value = null;
    } catch (e) {
      loadError.value = toAppError(e);
    }
  }
  async function create(password: string) {
    pendingKit.value = await ipc.vaultCreate(password);
    await refresh();
  }
  async function unlock(password: string) {
    await ipc.vaultUnlock(password);
    await refresh();
  }
  async function unlockKeychain() {
    await ipc.vaultUnlockKeychain();
    await refresh();
  }
  async function recover(kit: string, password: string) {
    pendingKit.value = await ipc.vaultRecover(kit, password);
    await refresh();
  }
  async function lock() {
    // A save that hangs does not keep the vault open: the text stays in memory until it opens again.
    await Promise.race([flushNoteDocs(), new Promise((done) => setTimeout(done, 3000))]);
    await ipc.vaultLock();
    await refresh();
  }
  async function setKeychain(enabled: boolean) {
    await ipc.vaultSetKeychain(enabled);
    await refresh();
  }

  /** User activity postpones the automatic lock; at most one call every 15 s. */
  let lastTouch = 0;
  function touch() {
    const now = Date.now();
    if (!ready.value || now - lastTouch < 15_000) return;
    lastTouch = now;
    void ipc.vaultTouch().catch(() => undefined);
  }

  return { status, loadError, pendingKit, ready, refresh, create, unlock, unlockKeychain, recover, lock, setKeychain, touch };
});
