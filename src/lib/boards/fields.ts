import type { CardField } from "@/ipc/bindings/CardField";
import type { CardFieldValue } from "@/ipc/bindings/CardFieldValue";

export function hasValue(v: CardFieldValue): boolean {
  switch (v.type) {
    case "option":
    case "user":
      return !!v.id;
    case "options":
      return !!v.ids.length;
    case "number":
      return Number.isFinite(v.value);
    default:
      return !!v.value.trim();
  }
}
/** Nothing required is missing. A field that cannot be filled in here never lets it go on. */
export const isFilled = (fields: CardField[], values: Record<string, CardFieldValue | undefined>) =>
  fields.every((f) => !f.required || (f.kind !== "unsupported" && !!values[f.id] && hasValue(values[f.id]!)));
