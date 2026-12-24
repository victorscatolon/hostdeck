/** Notes in the simulator. Returns `undefined` for commands that are not of the notes. */
type Args = Record<string, unknown>;

export function notesMock(emit: (event: string, payload: unknown) => void) {
  return (cmd: string, args: Args): unknown => {
    if (cmd === "notebook_list") return [];
    if (cmd === "note_save") emit("notes:changed", { trees: [], notes: [args.id], notebooks: false });
    return undefined;
  };
}
