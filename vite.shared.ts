import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import vue from "@vitejs/plugin-vue";
import type { UserConfig } from "vite";

const INHERITED = /(?<![\w$.\])])((?:[A-Za-z_$][\w$]*)(?:\.[A-Za-z_$][\w$]*)*)\.(toString|toLocaleString|valueOf|constructor|hasOwnProperty|isPrototypeOf|propertyIsEnumerable)(\s*=)(?![=>])/g;
/**
 * With Tauri's `freezePrototype`, `x.toString = f` throws: the inherited property is read-only.
 * xterm and sql-formatter do that. Creating the own property first preserves the protection.
 */
export const frozenPrototype = {
  name: "frozen-prototype",
  transform(code: string, id: string) {
    if (!id.includes("node_modules") || !/\.[cm]?js(\?|$)/.test(id)) return null;
    const out = code.replace(INHERITED, 'Object.defineProperty($1,"$2",{writable:true,configurable:true}).$2$3');
    return out === code ? null : { code: out, map: null };
  },
};

/** Common base between the app and the `dev/` simulator. */
export const shared = {
  plugins: [vue(), tailwindcss(), frozenPrototype],
  // The dev mode's pre-bundled dependencies do not go through the plugins above.
  optimizeDeps: { rolldownOptions: { plugins: [frozenPrototype] } },
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  define: {
    __VUE_OPTIONS_API__: false,
    __VUE_PROD_DEVTOOLS__: false,
    __VUE_PROD_HYDRATION_MISMATCH_DETAILS__: false,
    __VUE_I18N_FULL_INSTALL__: false,
    __VUE_I18N_LEGACY_API__: false,
    __INTLIFY_PROD_DEVTOOLS__: false,
  },
  clearScreen: false,
} satisfies UserConfig;
