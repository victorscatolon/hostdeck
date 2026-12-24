export const ROW_H = 24;
export const HEAD_H = 28;
/** Navegadores limitam a altura de um elemento (~17 a 33 milhões de px); acima disso a rolagem é escalada. */
const MAX_SCROLL = 12_000_000;

export class Geometry {
  /** Posição inicial de cada coluna, com o total na última casa. */
  offsets: Float64Array = new Float64Array(1);
  widths: number[] = [];
  gutter = 44;
  rows = 0;
  viewW = 0;
  viewH = 0;

  setColumns(widths: number[]) {
    this.widths = widths;
    this.offsets = new Float64Array(widths.length + 1);
    for (let i = 0; i < widths.length; i++) this.offsets[i + 1] = this.offsets[i] + widths[i];
  }
  setRows(rows: number, charW: number) {
    this.rows = rows;
    this.gutter = Math.max(40, String(rows).length * charW + 18);
  }

  get contentW() {
    return this.gutter + this.offsets[this.widths.length] + 40;
  }
  get realH() {
    return HEAD_H + this.rows * ROW_H + 8;
  }
  get scrollH() {
    return Math.min(MAX_SCROLL, this.realH);
  }
  /** Converte a rolagem do elemento em posição real, e vice-versa. */
  toReal(scrollTop: number) {
    const span = this.scrollH - this.viewH;
    return span <= 0 || this.realH <= MAX_SCROLL ? scrollTop : (scrollTop / span) * (this.realH - this.viewH);
  }
  toScroll(real: number) {
    const span = this.realH - this.viewH;
    return span <= 0 || this.realH <= MAX_SCROLL ? real : (real / span) * (this.scrollH - this.viewH);
  }

  rowRange(top: number): [first: number, last: number] {
    const first = Math.max(0, Math.floor(top / ROW_H));
    return [first, Math.min(this.rows - 1, Math.floor((top + this.viewH - HEAD_H - 1) / ROW_H))];
  }
  colRange(left: number): [first: number, last: number] {
    const n = this.widths.length;
    if (!n) return [0, -1];
    return [this.colAt(left), this.colAt(left + Math.max(0, this.viewW - this.gutter) - 1)];
  }
  /** Coluna na posição (sem a calha), por busca binária e limitada às existentes. */
  colAt(x: number): number {
    let lo = 0;
    let hi = this.widths.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (this.offsets[mid] <= x) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  hit(x: number, y: number, left: number, top: number) {
    const cx = x - this.gutter + left;
    const total = this.offsets[this.widths.length];
    const col = x < this.gutter ? -1 : cx >= total ? this.widths.length : this.colAt(cx);
    if (y < HEAD_H) {
      // A borda de redimensionar vale 4 px para cada lado da linha.
      for (const c of [col, col - 1]) {
        if (c >= 0 && c < this.widths.length && Math.abs(this.offsets[c + 1] - cx) <= 4) return { area: "resize" as const, row: -1, col: c };
      }
      return { area: "head" as const, row: -1, col };
    }
    const row = Math.floor((y - HEAD_H + top) / ROW_H);
    return { area: col === -1 ? ("gutter" as const) : ("cell" as const), row, col };
  }
}
