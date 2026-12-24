import type { CellValue } from "@/ipc/bindings/CellValue";
import type { RowEdit } from "@/ipc/bindings/RowEdit";
import type { Cell, Row } from "./data";

/** Pending changes of a table. Nothing goes to the database until the user reviews the SQL and applies. */
export class PendingEdits {
  readonly updates = new Map<number, Map<number, Cell>>();
  readonly deletes = new Set<number>();
  /** `undefined` = column not given: the database default applies. */
  readonly inserts: (Cell | undefined)[][] = [];

  get size() {
    return this.inserts.length + this.deletes.size + [...this.updates.keys()].filter((r) => !this.deletes.has(r)).length;
  }
  set(rows: Row[], row: number, col: number, value: Cell) {
    if (rows[row][col] === value) return this.revert(row, col);
    let cells = this.updates.get(row);
    if (!cells) this.updates.set(row, (cells = new Map<number, Cell>()));
    cells.set(col, value);
  }
  revert(row: number, col: number) {
    const cells = this.updates.get(row);
    cells?.delete(col);
    if (cells?.size === 0) this.updates.delete(row);
  }
  toggleDelete(row: number) {
    if (!this.deletes.delete(row)) this.deletes.add(row);
  }
  clear() {
    this.updates.clear();
    this.deletes.clear();
    this.inserts.length = 0;
  }

  /** The key always uses the original values, even when the key itself was edited. */
  toRowEdits(columns: string[], rows: Row[], keyColumns: string[]): RowEdit[] {
    const keyOf = (row: number): CellValue[] => keyColumns.map((column) => ({ column, value: rows[row][columns.indexOf(column)] }));
    const out: RowEdit[] = [...this.deletes].map((row) => ({ type: "delete", key: keyOf(row) }));
    for (const [row, cells] of this.updates) {
      if (this.deletes.has(row)) continue;
      out.push({ type: "update", key: keyOf(row), changes: [...cells].map(([c, value]) => ({ column: columns[c], value })) });
    }
    for (const cells of this.inserts) {
      out.push({ type: "insert", values: cells.flatMap((value, c) => (value === undefined ? [] : [{ column: columns[c], value }])) });
    }
    return out;
  }
}
