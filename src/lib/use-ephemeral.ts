import { onScopeDispose, shallowRef, watch } from "vue";

/**
 * Secret fetched on request and kept only here. It is forgotten when `shown` turns false or the component unmounts, and an
 * answer that arrives after that is thrown away.
 */
export function useEphemeral<T>(shown: () => boolean) {
  const value = shallowRef<T | null>(null);
  let turn = 0;
  function drop() {
    turn++;
    value.value = null;
  }
  async function load(fetch: () => Promise<T>) {
    const mine = ++turn;
    const fetched = await fetch();
    if (mine === turn && shown()) value.value = fetched;
  }
  watch(shown, (on) => !on && drop(), { flush: "sync" });
  onScopeDispose(drop);
  return { value, load, drop };
}
