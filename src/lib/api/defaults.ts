/** Empty pieces of a request. The records are in `collections/defaults.ts`. */
import type { ApiFormField } from "@/ipc/bindings/ApiFormField";
import type { ApiParam } from "@/ipc/bindings/ApiParam";

export { newApiAuth, newApiRequest, newApiSettings, newApiValue } from "./collections/defaults";
export const emptyParam = (key = "", value = ""): ApiParam => ({ key, value, enabled: true, description: "" });
export const emptyField = (key = "", value = ""): ApiFormField => ({ ...emptyParam(key, value), file: false, files: [], contentType: null });
