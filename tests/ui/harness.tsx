import "../../src/shared/theme/fonts.css";
import "../../src/shared/theme/tokens.css";
import "../../src/shared/theme/base.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { CommandError, PlanKind, Run_Serialize } from "../../src/shared/bindings";
import { App } from "../../src/app/App";
import {
  ANON_SCAN,
  CATALOG_INFO,
  FOUR_OFFERED_ITEMS,
  OS_INFO,
  buildAppliedRun,
  buildReport,
  buildRunSummary,
  buildScenarioPlans,
  type ScenarioId,
} from "./fixtures";

interface RecordedCall {
  cmd: string;
  args: unknown;
}

interface Faults {
  failSaveOnce: boolean;
  lostSaveReplyOnce: boolean;
  failRefreshOnce: boolean;
  delayApplyMs: number;
}

interface TestControl {
  calls: RecordedCall[];
  faults: Faults;
  getExcluded: () => string[];
  mutateEngineExcluded: (ids: string[], excluded: boolean) => void;
}

declare global {
  interface Window {
    __OSSI_TEST__?: TestControl;
  }
}

const params = new URLSearchParams(location.search);
const scenario = (params.get("scenario") ?? "four-offered") as ScenarioId;
const initialExcluded = new Set<string>(
  scenario === "four-deselected"
    ? FOUR_OFFERED_ITEMS.map((i) => i.tweak)
    : (params.get("excluded")?.split(",").filter(Boolean) ?? []),
);

const calls: RecordedCall[] = [];
const faults: Faults = {
  failSaveOnce: params.get("failSave") === "1",
  lostSaveReplyOnce: params.get("lostSaveReply") === "1",
  failRefreshOnce: params.get("failRefresh") === "1",
  delayApplyMs: Number(params.get("delayApplyMs") ?? 0),
};

let lastRun: Run_Serialize | null = null;
let uiPrefs = { measure: false, first_plan: "optimized" as PlanKind, welcomed: true };

window.__OSSI_TEST__ = {
  calls,
  faults,
  getExcluded: () => [...initialExcluded].sort(),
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
    switch (cmd) {
      case "launch_run":
        return null;
      case "startup_check":
        return { state: "ready", os: OS_INFO, last: lastRun ? buildRunSummary(lastRun) : null };
      case "account_status":
        return { state: "guest" };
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
      case "scan":
        return ANON_SCAN;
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
          if (excluded) initialExcluded.add(id);
          else initialExcluded.delete(id);
        }
        if (faults.lostSaveReplyOnce) {
          faults.lostSaveReplyOnce = false;
          return commandError({ kind: "internal", message: "lost IPC reply after commit" });
        }
        return [...initialExcluded].sort();
      }
      case "apply": {
        const { kind, revision } = args as { kind: PlanKind; excluded: string[]; revision: string };
        if (faults.delayApplyMs > 0) {
          await new Promise((resolve) => setTimeout(resolve, faults.delayApplyMs));
        }
        const plans = buildScenarioPlans(scenario, initialExcluded);
        const current = kind === "optimized" ? plans.optimized : plans.all_in;
        if (current.revision !== revision) {
          return commandError({
            kind: "apply",
            error: { error: "plan_changed", expected: revision, actual: current.revision },
          });
        }
        lastRun = buildAppliedRun(kind, current);
        return lastRun;
      }
      case "measure_after":
        return lastRun ? buildReport(lastRun) : null;
      case "report":
        return lastRun ? buildReport(lastRun) : null;
      case "history":
        return lastRun
          ? { runs: [buildRunSummary(lastRun)], owned: { [lastRun.id]: buildReport(lastRun).owned } }
          : { runs: [], owned: {} };
      case "update_status":
      case "update_check":
        return { state: "up_to_date", version: "0.1.0", build_id: 1765000000, latest: null, pending: [], checked_at: 1765000100, error: null };
      case "update_whats_new":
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
