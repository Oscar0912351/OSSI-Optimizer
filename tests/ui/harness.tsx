import "../../src/shared/theme/fonts.css";
import "../../src/shared/theme/tokens.css";
import "../../src/shared/theme/base.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { CleanupRecord_Serialize, CommandError, Measurement_Serialize, Phase, PlanKind, Run_Serialize } from "../../src/shared/bindings";
import { App } from "../../src/app/App";
import { useFlow } from "../../src/app/store";
import {
  ANON_SCAN,
  buildAutostartList,
  buildCleanupScan,
  buildRestorePoints,
  CATALOG_INFO,
  FOUR_OFFERED_ITEMS,
  OS_INFO,
  SCAN_ID,
  buildAppliedRun,
  buildIssueHistoryReport,
  buildMeasurement,
  buildReport,
  buildRunSummary,
  buildScenarioPlans,
  buildSingleUndoResult,
  buildWaitingRun,
  type ScenarioId,
  OPTIONAL_IDS,
} from "./fixtures";

interface RecordedCall {
  cmd: string;
  args: unknown;
}

type MeasureMode = "ok" | "disturbed" | "cancelled" | "fail";

interface Faults {
  /** The next call of this command finds the engine busy. */
  busyOnce: "scan" | "measure" | "apply" | null;
  failSaveOnce: boolean;
  lostSaveReplyOnce: boolean;
  failRefreshOnce: boolean;
  delayApplyMs: number;
  measureMode: MeasureMode;
  failAfterOnce: boolean;
}

interface TestControl {
  download: (percent: number) => void;
  calls: RecordedCall[];
  faults: Faults;
  getExcluded: () => string[];
  getLastRun: () => Run_Serialize | null;
  mutateEngineExcluded: (ids: string[], excluded: boolean) => void;
}

declare global {
  interface Window {
    __OSSI_TEST__?: TestControl;
  }
}

const params = new URLSearchParams(location.search);
const scenario = (params.get("scenario") ?? "four-offered") as ScenarioId;
const startMode = params.get("start") ?? "ready";
const unknownPcFields = params.get("unknownPc") === "1";
const pendingReboot = params.get("pendingReboot") === "1";
const persistState = params.get("persist") === "1";
const STORAGE_PREFIX = "__OSSI_HARNESS__:";

interface PersistedState {
  excluded: string[];
  lastRun: Run_Serialize | null;
  scanCount: number;
  currentScanId: string;
}

const persisted: PersistedState | null = (() => {
  if (!persistState || !window.name.startsWith(STORAGE_PREFIX)) return null;
  try {
    return JSON.parse(window.name.slice(STORAGE_PREFIX.length)) as PersistedState;
  } catch {
    return null;
  }
})();

const initialExcluded = new Set<string>(
  persisted
    ? persisted.excluded
    : scenario === "four-deselected"
      ? FOUR_OFFERED_ITEMS.map((i) => i.tweak)
      : (params.get("excluded")?.split(",").filter(Boolean) ?? []),
);

const calls: RecordedCall[] = [];
const faults: Faults = {
  busyOnce: null,
  failSaveOnce: params.get("failSave") === "1",
  lostSaveReplyOnce: params.get("lostSaveReply") === "1",
  failRefreshOnce: params.get("failRefresh") === "1",
  delayApplyMs: Number(params.get("delayApplyMs") ?? 0),
  measureMode: (params.get("measureMode") ?? "ok") as MeasureMode,
  failAfterOnce: params.get("failAfterOnce") === "1",
};

const autostartMode = params.get("autostart") ?? "stale";
const autostart = buildAutostartList(autostartMode);
let failAutostartSet = params.get("failAutostartSet") === "1";
const cleanupMode = params.get("cleanup") ?? "ok";
const restoreMode = params.get("restore") ?? "ok";
const restore = buildRestorePoints(restoreMode);
const restoreCreate = params.get("restoreCreate") ?? "created";
const cleanups: CleanupRecord_Serialize[] = [];
let cleanupStopped = false;

let scanCount = persisted?.scanCount ?? 0;
let currentScanId = persisted?.currentScanId ?? SCAN_ID;
let beforeBaseline: { scanId: string; revision: string; measurement: Measurement_Serialize } | null = null;
let lastRun: Run_Serialize | null = persisted
  ? persisted.lastRun
  : startMode === "history-issues"
    ? buildIssueHistoryReport().run
    : null;
const issueReport = startMode === "history-issues" ? buildIssueHistoryReport() : null;
let uiPrefs = { measure: params.get("measure") === "1", first_plan: "optimized" as PlanKind, welcomed: !params.has("welcome") };
const release = { version: "0.1.1", build_id: 1765010000, changes: [{ kind: "fixed" as const, text: "Example release note." }] };
const current = { version: "0.1.0", build_id: 1765000000, latest: null, pending: [], checked_at: 1765000100, error: null };
const earlierRelease = {
  version: release.version,
  build_id: 1765009000,
  changes: [
    { kind: "new" as const, text: "New feature." },
    { kind: "improved" as const, text: "Improved experience." },
  ],
};
const ready = { ...current, state: "ready" as const, latest: release, pending: [release, earlierRelease] };

function savePersisted() {
  if (!persistState) return;
  const payload: PersistedState = {
    excluded: [...initialExcluded].sort(),
    lastRun,
    scanCount,
    currentScanId,
  };
  window.name = STORAGE_PREFIX + JSON.stringify(payload);
}

window.__OSSI_TEST__ = {
  download: (percent) => {
    const flow = useFlow.getState();
    flow.onUpdateStatus({ ...ready, state: percent === 100 ? "ready" : "downloading" });
    flow.onUpdateProgress({ downloaded: percent, total: 100 });
  },
  calls,
  faults,
  getExcluded: () => [...initialExcluded].sort(),
  getLastRun: () => lastRun,
  mutateEngineExcluded: (ids, excluded) => {
    for (const id of ids) {
      if (excluded) initialExcluded.add(id);
      else initialExcluded.delete(id);
    }
  },
};

function commandError(error: CommandError): Promise<never> {
  return Promise.reject(error);
}

mockWindows("main");
mockIPC(
  async (cmd, args) => {
    calls.push({ cmd, args });
    if (faults.busyOnce === cmd) {
      faults.busyOnce = null;
      return commandError({ kind: "task_running" });
    }
    switch (cmd) {
      case "launch_run":
        return lastRun && lastRun.state === "pending_reboot" ? lastRun.id : null;
      case "clocks_turned_off":
        return [];
      case "startup_check":
        if (startMode === "waiting") {
          return { state: "waiting", os: OS_INFO, run: buildWaitingRun(), quarantined: [] };
        }
        if (lastRun && lastRun.state === "pending_reboot") {
          return { state: "waiting", os: OS_INFO, run: lastRun, quarantined: [] };
        }
        return { state: "ready", os: OS_INFO, last: lastRun ? buildRunSummary(lastRun) : null, quarantined: [] };
      case "account_status": {
        const handle = params.get("handle");
        return handle ? { state: "signed_in", handle, display_name: null, avatar: null, offline: false } : { state: "guest" };
      }
      case "app_info":
        return { name: "OSSI Optimizer", version: "0.1.0" };
      case "ui_prefs":
        return uiPrefs;
      case "set_ui_prefs": {
        const next = (args as { prefs: typeof uiPrefs }).prefs;
        uiPrefs = next;
        return null;
      }
      case "catalog_info":
        return CATALOG_INFO;
      case "excluded":
        return [...initialExcluded].sort();
      case "scan": {
        scanCount += 1;
        currentScanId = scanCount === 1 ? SCAN_ID : `${SCAN_ID}-${scanCount}`;
        beforeBaseline = null;
        if (unknownPcFields) {
          return {
            ...ANON_SCAN,
            scan_id: currentScanId,
            profile: {
              ...ANON_SCAN.profile,
              security: {
                ...ANON_SCAN.profile.security,
                tamper_protection: { unknown: "needs_elevation" },
                secure_boot: { unknown: "not_applicable" },
              },
            },
          };
        }
        return { ...ANON_SCAN, scan_id: currentScanId };
      }
      case "measure": {
        const { phase, revision } = args as { phase: Phase; revision: string | null };
        if (phase === "before") beforeBaseline = null;
        if (faults.measureMode === "cancelled") {
          return commandError({ kind: "measure", error: { error: "cancelled" } });
        }
        if (faults.measureMode === "fail") {
          return commandError({ kind: "internal", message: "simulated sampler failure" });
        }
        const measurement = buildMeasurement(phase, faults.measureMode === "disturbed" ? "disturbed" : "ok");
        if (phase === "before" && revision && measurement.status === "ok") {
          beforeBaseline = { scanId: currentScanId, revision, measurement };
        }
        return measurement;
      }
      case "cancel_measure":
        return null;
      case "build_plans":
        if (faults.failRefreshOnce) {
          faults.failRefreshOnce = false;
          return commandError({ kind: "internal", message: "simulated refresh failure" });
        }
        return buildScenarioPlans(scenario, initialExcluded);
      case "plan_warnings":
        return [];
      case "set_excluded": {
        const { ids, excluded } = args as { ids: string[]; excluded: boolean };
        if (faults.failSaveOnce) {
          faults.failSaveOnce = false;
          return commandError({
            kind: "apply",
            error: {
              error: "store",
              store: { error: "io", path: "preferences.json", action: "written", message: "simulated disk error" },
            },
          });
        }
        for (const id of ids) {
          // An optional change is off by default; what is kept is that it is on.
          if (OPTIONAL_IDS.has(id)) {
            if (excluded) initialExcluded.delete(`+${id}`);
            else initialExcluded.add(`+${id}`);
          } else if (excluded) initialExcluded.add(id);
          else initialExcluded.delete(id);
        }
        beforeBaseline = null;
        savePersisted();
        if (faults.lostSaveReplyOnce) {
          faults.lostSaveReplyOnce = false;
          return commandError({ kind: "internal", message: "lost IPC reply after commit" });
        }
        return [...initialExcluded].filter((id) => !id.startsWith("+")).sort();
      }
      case "apply": {
        const { kind, revision, withMeasurement } = args as {
          kind: PlanKind;
          excluded: string[];
          revision: string;
          withMeasurement: boolean;
        };
        const baseline =
          withMeasurement && beforeBaseline && beforeBaseline.scanId === currentScanId && beforeBaseline.revision === revision
            ? beforeBaseline.measurement
            : null;
        beforeBaseline = null;
        if (faults.delayApplyMs > 0) {
          await new Promise((resolve) => setTimeout(resolve, faults.delayApplyMs));
        }
        const plans = buildScenarioPlans(scenario, initialExcluded);
        const current = plans[kind];
        if (current.revision !== revision) {
          return commandError({
            kind: "apply",
            error: { error: "plan_changed", expected: revision, actual: current.revision },
          });
        }
        const applied = buildAppliedRun(kind, current, baseline, currentScanId);
        if (pendingReboot && applied.items.some((i) => i.tweak === "gaming.hags.on")) {
          lastRun = {
            ...applied,
            state: "pending_reboot",
            finished_at: null,
            items: applied.items.map((i) =>
              i.tweak === "gaming.hags.on" ? { ...i, status: "pending_reboot" as const } : i,
            ),
            reopen: {
              state: "scheduled",
              at: "2026-01-15T10:01:02Z",
              expires_at: "2026-01-22T10:01:02Z",
              detail: null,
            },
          };
        } else {
          lastRun = applied;
        }
        savePersisted();
        return lastRun;
      }
      case "set_reopen_after_restart": {
        const { on } = args as { run: string; on: boolean };
        const reopen = {
          state: on ? ("scheduled" as const) : ("turned_off" as const),
          at: "2026-01-15T10:01:03Z",
          expires_at: on ? "2026-01-22T10:01:02Z" : null,
          detail: null,
        };
        if (lastRun) {
          lastRun = { ...lastRun, reopen };
          savePersisted();
        }
        return reopen;
      }
      case "confirm_run": {
        if (lastRun && lastRun.state === "pending_reboot") {
          const changes = lastRun.items
            .filter((i) => i.status === "pending_reboot")
            .map((i) => ({ tweak: i.tweak, from: "pending_reboot" as const, to: "applied" as const }));
          lastRun = {
            ...lastRun,
            state: "completed",
            finished_at: "2026-01-15T10:03:00Z",
            confirmed_at: "2026-01-15T10:03:00Z",
            reopen: null,
            items: lastRun.items.map((i) =>
              i.status === "pending_reboot" ? { ...i, status: "applied" as const } : i,
            ),
          };
          savePersisted();
          return { restart: { restart: "done" }, changes, run: lastRun };
        }
        return { restart: { restart: "done" }, changes: [], run: lastRun ?? buildWaitingRun() };
      }
      case "measure_after": {
        if (faults.failAfterOnce) {
          faults.failAfterOnce = false;
          return commandError({ kind: "internal", message: "simulated after-measurement failure" });
        }
        if (lastRun && lastRun.measurements.before && !lastRun.measurements.after) {
          lastRun = {
            ...lastRun,
            measurements: { ...lastRun.measurements, after: buildMeasurement("after", "ok") },
          };
          savePersisted();
        }
        return lastRun ? buildReport(lastRun) : null;
      }
      case "report": {
        const { run } = (args as { run?: string }) ?? {};
        if (issueReport && (!run || run === issueReport.run.id)) return issueReport;
        return lastRun ? buildReport(lastRun) : null;
      }
      case "undo": {
        const { run, only } = args as { run: string; only: string[] | null; force: boolean };
        const target = only?.[0];
        if (target) {
          initialExcluded.add(target);
          if (lastRun && lastRun.id === run) {
            lastRun = {
              ...lastRun,
              undo: [...lastRun.undo, { at: "2026-01-16T10:00:00Z", tweak: target, status: "restored", released: [0], error: null, after_crash: false }],
            };
          }
          savePersisted();
          return buildSingleUndoResult(run, target);
        }
        const alreadyUndone = new Set((lastRun?.undo ?? []).filter((u) => u.status === "restored").map((u) => u.tweak));
        const remaining = (lastRun?.items ?? []).filter((i) => i.status === "applied" && !alreadyUndone.has(i.tweak));
        if (lastRun && lastRun.id === run) {
          lastRun = {
            ...lastRun,
            undo: [
              ...lastRun.undo,
              ...remaining.map((i) => ({
                at: "2026-01-16T10:05:00Z",
                tweak: i.tweak,
                status: "restored" as const,
                released: [0],
                error: null,
                after_crash: false,
              })),
            ],
          };
          savePersisted();
        }
        const items = remaining.map((i) => ({
          run,
          tweak: i.tweak,
          status: "restored" as const,
          error: null,
        }));
        return { items, reboot: "none" };
      }
      case "history":
        if (issueReport) {
          return {
            runs: [buildRunSummary(issueReport.run)],
            owned: { [issueReport.run.id]: issueReport.owned },
            cleanups,
          };
        }
        return lastRun
          ? { runs: [buildRunSummary(lastRun)], owned: { [lastRun.id]: buildReport(lastRun).owned }, cleanups }
          : { runs: [], owned: {}, cleanups };
      case "autostart_list":
        if (autostartMode === "error") return commandError({ kind: "autostart", error: { error: "other_user" } });
        return structuredClone(autostart);
      case "autostart_set": {
        const { id, enabled } = args as { id: string; enabled: boolean };
        if (failAutostartSet) {
          failAutostartSet = false;
          return commandError({ kind: "autostart", error: { error: "not_verified", id } });
        }
        const found = autostart.entries.find((e) => e.id === id);
        if (!found) return commandError({ kind: "autostart", error: { error: "not_found", id } });
        found.enabled = enabled;
        return enabled;
      }
      case "cleanup_scan": {
        if (cleanupMode === "error") return commandError({ kind: "cleanup", error: { error: "other_user" } });
        const scan = buildCleanupScan(cleanupMode);
        for (const [n, item] of scan.items.entries()) {
          await new Promise((r) => setTimeout(r, Number(params.get("cleanupScanMs") ?? 0)));
          await emit("cleanup://scan-progress", { item, done: n + 1, total: scan.items.length });
        }
        return scan;
      }
      case "cleanup_run": {
        const { ids } = args as { ids: string[] };
        if (cleanupMode === "busy") return commandError({ kind: "cleanup", error: { error: "store", store: { error: "busy" } } });
        cleanupStopped = false;
        const items: CleanupRecord_Serialize["items"] = [];
        for (const [index, id] of ids.entries()) {
          const outcome = cleanupStopped ? { outcome: "cancelled" as const } : id === "cache.shaders" && cleanupMode === "partly" ? { outcome: "failed" as const, message: "in use" } : { outcome: "done" as const };
          await emit("cleanup://progress", { id, index, total: ids.length, outcome: null });
          await new Promise((r) => setTimeout(r, Number(params.get("cleanupStepMs") ?? 50)));
          await emit("cleanup://progress", { id, index, total: ids.length, outcome });
          items.push({ id, estimate_bytes: outcome.outcome === "done" ? 1_000_000_000 : null, skipped_files: 0, outcome });
        }
        const record = { id: `000000000000000${cleanups.length + 1}`, schema: 1, drive: "C:", started_at: "2026-12-14T10:01:00Z", finished_at: "2026-12-14T10:02:00Z", free_before: 1_287_000_000_000, free_after: 1_290_865_000_000, items, optimize: null };
        cleanups.unshift(record);
        return record;
      }
      case "cancel_cleanup":
        cleanupStopped = true;
        return null;
      case "cleanup_optimize": {
        const record = { id: `000000000000000${cleanups.length + 1}`, schema: 1, drive: "C:", started_at: "2026-12-14T10:03:00Z", finished_at: "2026-12-14T10:04:00Z", free_before: 1_290_865_000_000, free_after: 1_290_865_000_000, items: [], optimize: { action: "retrim" as const, outcome: { outcome: "done" as const } } };
        cleanups.unshift(record);
        return record;
      }
      case "restore_points_list":
        if (restoreMode === "error") return commandError({ kind: "restore_point", error: { error: "unreadable", reason: "needs_elevation" } });
        return structuredClone(restore);
      case "restore_point_create": {
        const { name } = args as { name: string };
        if (restoreCreate === "error") return commandError({ kind: "restore_point", error: { error: "not_verified", sequence: 43 } });
        if (restoreCreate === "reused") {
          return { point: { outcome: "reused", sequence: 42, created_at: "2026-12-13T21:04:00Z", code: null, duration_ms: 900 }, list: structuredClone(restore) };
        }
        const sequence = (restore.points[0]?.sequence ?? 0) + 1;
        restore.points.unshift({ sequence, name, kind: "settings", created_at: "2026-12-14T10:05:00Z", run: null, by_ossi: true });
        return { point: { outcome: "created", sequence, created_at: "2026-12-14T10:05:00Z", code: null, duration_ms: 4200 }, list: structuredClone(restore) };
      }
      case "restore_point_delete": {
        const { sequence } = args as { sequence: number };
        if (!restore.points.some((p) => p.sequence === sequence)) return commandError({ kind: "restore_point", error: { error: "not_found", sequence } });
        restore.points = restore.points.filter((p) => p.sequence !== sequence);
        return structuredClone(restore);
      }
      case "autostart_start_recording":
        autostart.record.recorder = "running";
        return "running";
      case "update_status": {
        const state = params.get("update") ?? "up_to_date";
        if (state === "ready") return ready;
        if (state === "failed") return { ...current, state, error: { reason: "network", message: "test network error" } };
        return { ...current, state };
      }
      case "update_check":
        return { ...current, state: "up_to_date" };
      case "update_install":
        return commandError({ kind: "update", error: { reason: "run_waiting" } });
      case "update_whats_new":
        if (params.has("notes")) return { from_build_id: 1765000000, to_build_id: release.build_id, version: release.version, releases: [release] };
        return null;
      case "update_whats_new_dismiss":
        return null;
      case "plugin:window|is_maximized":
        return false;
      default:
        return null;
    }
  },
  { shouldMockEvents: true },
);

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
