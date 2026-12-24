/** Execução de um script: acumula os eventos do canal em um resultado por instrução. */
import { markRaw, reactive } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { EditableTable } from "@/ipc/bindings/EditableTable";
import type { QueryEvent } from "@/ipc/bindings/QueryEvent";
import type { ResultColumn } from "@/ipc/bindings/ResultColumn";
import type { Row } from "./grid/data";

export interface StatementResult {
  index: number;
  sql: string;
  columns: ResultColumn[] | null;
  editable: EditableTable | null;
  /** Fora da reatividade: pode ter centenas de milhares de linhas. */
  rows: Row[];
  count: number;
  hasMore: boolean;
  summary: { affected: number; returned: number; elapsedMs: number } | null;
  error: AppError | null;
}

export class QueryRun {
  readonly state = reactive({
    results: [] as StatementResult[],
    running: true,
    /** Instrução parada em uma página cheia, à espera de `dbFetchMore`. */
    pausedAt: null as number | null,
  });
  queryId: string | null = null;

  handle(e: QueryEvent) {
    const { state } = this;
    if (e.type === "finished") {
      state.running = false;
      state.pausedAt = null;
      for (const r of state.results) r.hasMore = false;
      return;
    }
    if (e.type === "statement") {
      state.results.push({ index: e.index, sql: e.sql, columns: null, editable: null, rows: markRaw([]), count: 0, hasMore: false, summary: null, error: null });
      return;
    }
    let r = state.results.find((x) => x.index === e.index);
    if (!r) {
      this.handle({ type: "statement", index: e.index, sql: "" });
      r = state.results.at(-1)!;
    }
    switch (e.type) {
      case "columns":
        r.columns = markRaw(e.columns);
        r.editable = e.editable;
        break;
      case "rows":
        for (const row of e.rows) r.rows.push(row);
        r.count = r.rows.length;
        break;
      case "pageEnd":
        r.hasMore = true;
        state.pausedAt = e.index;
        break;
      case "statementDone":
        r.hasMore = false;
        r.summary = { affected: e.rowsAffected, returned: e.rowsReturned, elapsedMs: e.elapsedMs };
        break;
      case "failed":
        r.hasMore = false;
        r.error = e.error;
        break;
    }
  }
  /** A chamada falhou antes de qualquer evento. */
  fail(error: AppError, sql: string) {
    this.handle({ type: "statement", index: -1, sql });
    this.handle({ type: "failed", index: -1, error });
    this.handle({ type: "finished" });
  }
}
