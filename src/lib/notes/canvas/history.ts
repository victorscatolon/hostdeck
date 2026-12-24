/** Undo and redo over immutable values. Changes with the same `merge` key in a row become one step. */
export class History<T> {
  private past: T[] = [];
  private future: T[] = [];
  private lastMerge: string | null = null;
  private lastAt = 0;
  constructor(public current: T, private readonly limit = 200) {}

  push(next: T, merge: string | null = null, now = Date.now()) {
    if (next === this.current) return;
    if (merge === null || merge !== this.lastMerge || now - this.lastAt > 1000) {
      this.past.push(this.current);
      if (this.past.length > this.limit) this.past.shift();
    }
    this.lastMerge = merge;
    this.lastAt = now;
    this.future = [];
    this.current = next;
  }
  /** Text that came from outside: undoing past it would throw away someone else's change. */
  reset(value: T) {
    this.past = [];
    this.future = [];
    this.lastMerge = null;
    this.current = value;
  }
  get canUndo() {
    return this.past.length > 0;
  }
  get canRedo() {
    return this.future.length > 0;
  }
  undo(): T {
    if (this.past.length) {
      this.future.push(this.current);
      this.current = this.past.pop()!;
      this.lastMerge = null;
    }
    return this.current;
  }
  redo(): T {
    if (this.future.length) {
      this.past.push(this.current);
      this.current = this.future.pop()!;
      this.lastMerge = null;
    }
    return this.current;
  }
}
