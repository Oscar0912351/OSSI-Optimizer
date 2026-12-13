import type { ItemStatus, Owned, RunItem_Serialize, RunReport_Serialize, Run_Serialize, UndoStatus } from "../../shared/bindings";
import { en } from "../../shared/i18n/en";

export function statusText(status: ItemStatus): string {
  if (typeof status === "object") {
    const cause = status.skipped;
    if (cause === "already_set") return en.status.already_set;
    if (typeof cause === "object" && cause.requires_failed) return en.status.requires_failed;
    return en.status.skipped;
  }
  return en.status[status];
}

/** The newest undo of an item that restored it, if any (05 §10). */
export function undoneAs(run: Run_Serialize, item: RunItem_Serialize): UndoStatus | null {
  const record = [...run.undo].reverse().find((r) => r.tweak === item.tweak && (r.status === "restored" || r.status === "restored_pending_reboot"));
  return record?.status ?? null;
}

/** True when the newest undo record for this setting reported external drift (`changed_by_others`). */
export function driftedAs(run: Run_Serialize, item: RunItem_Serialize): boolean {
  const latest = [...run.undo].reverse().find((r) => r.tweak === item.tweak);
  return latest?.status === "drifted";
}

export function isOwnedByRun(owned: Owned | undefined, tweak: string): boolean {
  if (!owned) return true;
  return owned.undoable.includes(tweak) || owned.irreversible.includes(tweak);
}

/** Concrete target count recorded in snapshots across a run (falls back to 1 per item when no snapshot). */
export function runTargetCount(run: Run_Serialize): number {
  return run.items.reduce((sum, item) => sum + Math.max(1, item.snapshot?.ops.length ?? 1), 0);
}

export type Bucket = "problems" | "waiting" | "applied" | "superseded" | "undone" | "skipped";

/** Where an item is listed in the report: failures, drift and put back first (07 §5.7). */
export function bucketOf(run: Run_Serialize, item: RunItem_Serialize, owned?: Owned): Bucket {
  if (undoneAs(run, item)) return "undone";
  const s = item.status;
  if (s === "failed" || s === "failed_not_restored" || s === "reverted" || s === "not_effective") return "problems";
  if (driftedAs(run, item)) return "problems";
  if (s === "pending_reboot" || s === "pending_sign_out" || s === "in_progress") return "waiting";
  if (s === "applied") {
    return isOwnedByRun(owned, item.tweak) ? "applied" : "superseded";
  }
  return "skipped";
}

export interface ReportSummary {
  total: number;
  targets: number;
  verifiedAtRun: number;
  tracked: number;
  problems: number;
  waiting: number;
  undone: number;
  superseded: number;
  drifted: number;
  skipped: number;
  hasPostRunChanges: boolean;
}

/** Single source of truth for dial, headline and facts so they never contradict each other. */
export function reportSummary(report: RunReport_Serialize): ReportSummary {
  const { run, owned } = report;
  let verifiedAtRun = 0;
  let tracked = 0;
  let problems = 0;
  let waiting = 0;
  let undone = 0;
  let superseded = 0;
  let drifted = 0;
  let skipped = 0;

  for (const item of run.items) {
    if (item.status === "applied") verifiedAtRun += 1;
    if (driftedAs(run, item)) drifted += 1;
    switch (bucketOf(run, item, owned)) {
      case "applied":
        tracked += 1;
        break;
      case "problems":
        problems += 1;
        break;
      case "waiting":
        waiting += 1;
        break;
      case "undone":
        undone += 1;
        break;
      case "superseded":
        superseded += 1;
        break;
      case "skipped":
        skipped += 1;
        break;
    }
  }

  return {
    total: run.items.length,
    targets: runTargetCount(run),
    verifiedAtRun,
    tracked,
    problems,
    waiting,
    undone,
    superseded,
    drifted,
    skipped,
    hasPostRunChanges: undone > 0 || superseded > 0 || drifted > 0,
  };
}
