// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** History strategies — pluggable undo/back implementations. */

/** Strategy for tracking passage history and variable snapshots. */
// HANDWRITTEN
export interface HistoryStrategy {
  /** Record a new moment. */
  push(title: string, vars: Record<string, any>): void;
  /** Pop the most recent moment and return the restored state,
   *  or undefined if history is empty/at the start. */
  pop(): { title: string; vars: Record<string, any> } | undefined;
  /** Peek at the current passage title without popping. */
  peek(): string | undefined;
  /** Number of moments in history. */
  readonly length: number;
  /** All passage titles in order. */
  titles(): string[];
  /** Count how many times a passage appears in history. */
  countVisits(title: string): number;
  /** Check if a passage has ever been visited (across all history, including popped). */
  hasVisited(title: string): boolean;
  /** Forget the n most recent undos. -1 forgets all (keep only current). */
  forgetUndos(n: number): void;
  /** Clear the visited set. */
  forgetVisits(): void;
}

/** JSON.stringify that refuses values the JSON round trip would silently
 *  change or drop (Map, Set, functions, symbols, bigint, undefined,
 *  non-finite numbers, and objects that are not plain objects or arrays). */
// HANDWRITTEN
export function jsonStringifyStrict(value: unknown): string {
  return JSON.stringify(value, function (this: any, key: string, v: unknown) {
    const raw = this[key];
    if (raw === undefined || typeof raw === "function" || typeof raw === "symbol" || typeof raw === "bigint") {
      throw new Error(`[platform] value at "${key}" (${typeof raw}) cannot be represented in JSON without loss`);
    }
    if (typeof raw === "number" && !Number.isFinite(raw)) {
      throw new Error(`[platform] number at "${key}" (${raw}) cannot be represented in JSON without loss`);
    }
    if (typeof raw === "object" && raw !== null) {
      const proto = Object.getPrototypeOf(raw);
      if (proto !== Object.prototype && proto !== Array.prototype && proto !== null) {
        throw new Error(`[platform] object at "${key}" (${proto?.constructor?.name ?? "unknown prototype"}) cannot be represented in JSON without loss`);
      }
    }
    return v;
  });
}

function cloneStrict<T>(value: T): T {
  return JSON.parse(jsonStringifyStrict(value));
}

interface Moment {
  title: string;
  variables: Record<string, any>;
}

/** Full clone per moment — simple, works for small state. */
// HANDWRITTEN
export function snapshotHistory(): HistoryStrategy {
  const history: Moment[] = [];
  const visited = new Set<string>();

  return {
    push(title: string, vars: Record<string, any>) {
      visited.add(title);
      history.push({
        title,
        variables: cloneStrict(vars),
      });
    },

    pop(): { title: string; vars: Record<string, any> } | undefined {
      if (history.length <= 1) return undefined;
      history.pop();
      const prev = history[history.length - 1]!;
      return {
        title: prev.title,
        vars: cloneStrict(prev.variables),
      };
    },

    peek(): string | undefined {
      const top = history[history.length - 1];
      return top?.title;
    },

    get length() { return history.length; },

    titles(): string[] {
      return history.map(m => m.title);
    },

    countVisits(title: string): number {
      let count = 0;
      for (const m of history) {
        if (m.title === title) count++;
      }
      return count;
    },

    hasVisited(title: string): boolean {
      return visited.has(title);
    },

    forgetUndos(n: number): void {
      if (n < -1) throw new Error(`[platform] forgetUndos(${n}) is not defined (only -1 and non-negative counts)`);
      if (n < 0) {
        if (history.length > 1) {
          const current = history[history.length - 1]!;
          history.length = 0;
          history.push(current);
        }
      } else {
        const keep = Math.max(1, history.length - n);
        history.splice(0, history.length - keep);
      }
    },

    forgetVisits(): void {
      visited.clear();
    },
  };
}

interface Diff {
  title: string;
  /** Keys that changed, with their previous values. undefined = key was added (didn't exist before). */
  changes: Map<string, any>;
  /** Keys that were removed (existed before this moment, not after). */
  removed: string[];
}

/** Diff-based — stores only changed keys per transition.
 *  More memory-efficient for large state with small per-passage changes. */
// HANDWRITTEN
export function diffHistory(): HistoryStrategy {
  // The first moment is a full snapshot; subsequent moments store diffs.
  const history: Array<{ title: string; snapshot?: Record<string, any>; diff?: Diff }> = [];
  const visited = new Set<string>();
  // Cache of the current variables state (the latest snapshot, with all diffs applied).
  let currentVars: Record<string, any> = {};

  return {
    push(title: string, vars: Record<string, any>) {
      visited.add(title);
      if (history.length === 0) {
        // First moment — full snapshot
        currentVars = cloneStrict(vars);
        history.push({ title, snapshot: cloneStrict(vars) });
      } else {
        // Compute diff: what changed from currentVars to vars
        const changes = new Map<string, any>();
        const removed: string[] = [];

        // Check for changed or added keys
        for (const key of Object.keys(vars)) {
          const oldVal = currentVars[key];
          const newVal = vars[key];
          if (JSON.stringify(oldVal) !== JSON.stringify(newVal)) {
            changes.set(key, oldVal !== undefined ? cloneStrict(oldVal) : undefined);
          }
        }
        // Check for removed keys
        for (const key of Object.keys(currentVars)) {
          if (!(key in vars)) {
            removed.push(key);
            changes.set(key, cloneStrict(currentVars[key]));
          }
        }

        currentVars = cloneStrict(vars);
        history.push({ title, diff: { title, changes, removed } });
      }
    },

    pop(): { title: string; vars: Record<string, any> } | undefined {
      if (history.length <= 1) return undefined;
      const popped = history.pop()!;

      // Undo the diff to restore previous state
      if (popped.diff) {
        // Restore changed keys to their previous values
        for (const [key, oldVal] of popped.diff.changes) {
          if (oldVal === undefined) {
            delete currentVars[key];
          } else {
            currentVars[key] = cloneStrict(oldVal);
          }
        }
        // Re-add removed keys
        for (const key of popped.diff.removed) {
          const oldVal = popped.diff.changes.get(key);
          if (oldVal !== undefined) {
            currentVars[key] = cloneStrict(oldVal);
          }
        }
      } else {
        throw new Error("[platform] diffHistory: a non-first moment has no diff");
      }

      const prev = history[history.length - 1]!;
      return {
        title: prev.title,
        vars: cloneStrict(currentVars),
      };
    },

    peek(): string | undefined {
      const top = history[history.length - 1];
      return top?.title;
    },

    get length() { return history.length; },

    titles(): string[] {
      return history.map(m => m.title);
    },

    countVisits(title: string): number {
      let count = 0;
      for (const m of history) {
        if (m.title === title) count++;
      }
      return count;
    },

    hasVisited(title: string): boolean {
      return visited.has(title);
    },

    forgetUndos(n: number): void {
      if (n < -1) throw new Error(`[platform] forgetUndos(${n}) is not defined (only -1 and non-negative counts)`);
      if (n >= 0) throw new Error("[platform] diffHistory.forgetUndos(n >= 0) is not implemented");
      if (history.length > 1) {
        // Collapse to a single snapshot of current state
        const current = history[history.length - 1]!;
        history.length = 0;
        history.push({ title: current.title, snapshot: cloneStrict(currentVars) });
      }
    },

    forgetVisits(): void {
      visited.clear();
    },
  };
}
