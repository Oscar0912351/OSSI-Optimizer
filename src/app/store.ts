import { create } from "zustand";
import {
  commands,
  type AccountNotice,
  type AccountStatus_Serialize,
  type AutostartList_Serialize,
  type CleanupOutcome,
  type CleanupItem_Serialize,
  type CleanupProgress,
  type CleanupScanProgress_Serialize,
  type DriveAction,
  type CleanupRecord_Serialize,
  type CleanupScan_Serialize,
  type ApplyProgress,
  type CommandError,
  type External,
  type History_Serialize,
  type ItemStatus,
  type MeasureProgress,
  type OsInfo,
  type PlanKind,
  type Plans_Serialize,
  type Provider,
  type Restart,
  type RestorePointList_Serialize,
  type RestorePoint_Serialize,
  type RunReport_Serialize,
  type RunSummary_Serialize,
  type Run_Serialize,
  type ScanProgress,
  type SignInStep_Serialize,
  type ScanResult_Serialize,
  type Startup_Serialize,
  type TweakInfo,
  type UiPrefs,
  type UndoReport_Serialize,
  type UpdateProgress,
  type UpdateStatus_Serialize,
  type WhatsNew_Serialize,
  type Warning,
} from "../shared/bindings";
import { addsNothing, planOf } from "../screens/plans/planText";
import { en, tweakTitle } from "../shared/i18n/en";

/** Start-up states that are a screen of their own (07 §5.1). */
export type Blocking = Extract<
  Startup_Serialize,
  { state: "version_unknown" | "unsupported" | "not_elevated" | "data_folder" | "busy" | "recovery_failed" }
>;


/** Why a before-apply idle baseline did not finish cleanly (E3). */
export type MeasureIssue =
  | { kind: "cancelled" }
  | { kind: "disturbed"; discarded: number; total: number }
  | { kind: "failed"; error: CommandError };

export type PlanReadyScreen = {
  name: "plan_ready";
  os: OsInfo;
  scan: ScanResult_Serialize;
  plans: Plans_Serialize;
  warnings: Warning[];
  /** The plan the dial and the sheet show (07b §10). */
  view: PlanKind;
  saving: boolean;
  /** True while a deselection write or plan refresh has not yet confirmed the displayed plan. */
  stale: boolean;
  error: CommandError | null;
};

/** The flow (01 §7): one screen per state. */
export type Screen =
  | { name: "booting" }
  | { name: "blocked"; startup: Blocking }
  | { name: "recovered"; os: OsInfo; runs: RunSummary_Serialize[] }
  | { name: "waiting"; os: OsInfo; run: Run_Serialize; checking: boolean; restart: Restart | null; error: CommandError | null }
  | { name: "idle"; os: OsInfo; last: RunSummary_Serialize | null }
  | { name: "scanning"; os: OsInfo; progress: ScanProgress | null }
  | {
      name: "measuring";
      os: OsInfo;
      planScreen: PlanReadyScreen;
      kind: PlanKind;
      revision: string;
      progress: MeasureProgress | null;
      issue: MeasureIssue | null;
    }
  | PlanReadyScreen
  | { name: "applying"; os: OsInfo; kind: PlanKind; run: Run_Serialize | null; statuses: Record<string, ItemStatus>; stopping: boolean }
  | {
      name: "after";
      os: OsInfo;
      run: Run_Serialize;
      progress: MeasureProgress | null;
      issue: { kind: "failed"; error: CommandError } | null;
    }
  | { name: "report"; os: OsInfo; report: RunReport_Serialize }
  | { name: "failed"; os: OsInfo | null; error: CommandError };

export type Tab = "optimize" | "startup" | "cleanup" | "restore" | "history" | "pc" | "settings";
/** What the stage shows: a tab, or the sign-in screen over it (plan 11 §1). */
export type Page = Tab | "account";

/** While the engine works, the pages stay where they are (07 §2, §6). */
export const BUSY: Screen["name"][] = ["booting", "blocked", "scanning", "measuring", "applying", "after"];

/** The History tab, beside the flow (07 §5.8). */
export interface HistoryState {
  data: History_Serialize | null;
  error: CommandError | null;
  /** A run opened from the list. `report` is null while it loads. */
  open: { id: string; report: RunReport_Serialize | null; error: CommandError | null } | null;
}

/** The Startup tab (plan 15): the list, and what is being written. */
export interface AutostartState {
  data: AutostartList_Serialize | null;
  error: CommandError | null;
  loading: boolean;
  /** Apps whose switch is being written; shown only once read back. */
  pending: string[];
  /** The Diagnostic Policy Service is being started (15 §10 F2). */
  starting: boolean;
}

/** The Restore tab (plan 17): Windows' restore points and what is being written. */
export interface RestoreState {
  data: RestorePointList_Serialize | null;
  error: CommandError | null;
  loading: boolean;
  /** Windows is creating a point; the dialog stays until it answers. */
  creating: boolean;
  /** The point being deleted. */
  deleting: number | null;
  /** What the last Create did, shown until the list is read again. */
  created: RestorePoint_Serialize | null;
}

/** The Cleanup tab (plan 16). */
export interface CleanupState {
  data: CleanupScan_Serialize | null;
  error: CommandError | null;
  loading: boolean;
  /** While a scan runs: each category as soon as Windows has measured it. */
  scanning: { done: number; total: number; found: CleanupItem_Serialize[] } | null;
  /** Category ids; what the user chose last time, or what costs nothing. */
  selected: string[];
  /** A cleanup or drive optimization runs. */
  running: { mode: "clean"; ids: string[]; current: number; outcomes: Record<string, CleanupOutcome>; stopping: boolean } | { mode: "optimize"; action: DriveAction; elapsed: number } | null;
  /** What the last cleanup did, shown until Done. */
  result: CleanupRecord_Serialize | null;
}

/** Dialogs over the screen; Esc closes the ones that may close (07 §6). */
export type Overlay =
  | { name: "confirm_all_in" }
  | { name: "confirm_cleanup" }
  | { name: "create_point" }
  | { name: "confirm_delete_point"; sequence: number }
  | { name: "confirm_undo"; run: string | null; undoable: string[]; irreversible: number }
  | { name: "undoing" }
  | { name: "undo_result"; result: UndoReport_Serialize; run: string | null; single: string | null }
  | { name: "undo_failed"; error: CommandError };

export interface Toast {
  id: number;
  text: string;
  action?: { label: string; run: () => void };
  /** Something did not happen: shown with a warning mark instead of a check. */
  failed?: boolean;
}

interface Flow {
  screen: Screen;
  tab: Tab;
  history: HistoryState;
  autostart: AutostartState;
  cleanup: CleanupState;
  restore: RestoreState;
  /** The newest scan of this session, for the This PC page (07b §10). */
  lastScan: ScanResult_Serialize | null;
  /** What the UI shows about each tweak, from the engine's catalogue. */
  catalog: Record<string, TweakInfo>;
  overlay: Overlay | null;
  /** The tweak whose Undo runs in the report. */
  undoingTweak: string | null;
  toasts: Toast[];
  /** The window asked to close during an apply (05 §7.4). */
  closeRequested: boolean;
  /** Sign-in is identity only (B11); nothing in the flow reads it. */
  account: AccountStatus_Serialize;
  /** The sign-in screen is open (plan 11 §1, B44). */
  accountOpen: boolean;
  /** What the app remembers between starts (plan 11 §3). */
  prefs: UiPrefs;
  /** The app's version, for Settings. Null until the engine has answered. */
  version: string | null;
  /** The changes deselected for future plans (B27), for Settings. `ids` is null until read. */
  excluded: { ids: string[] | null; error: CommandError | null; saving: boolean };
  /** The last known update status, null until the engine has answered (08 §7.2). */
  update: UpdateStatus_Serialize | null;
  /** Download percent 0–100 while an update downloads, otherwise null. */
  updatePct: number | null;
  /** Notes of the update that just finished, shown once (null = none or seen). */
  whatsNew: WhatsNew_Serialize | null;
  updateNotesOpen: "installed" | "pending" | null;
  updateIssue: string | null;
  /** A manual check or install runs. */
  updateBusy: "check" | "install" | null;

  setPrefs: (patch: Partial<UiPrefs>) => Promise<void>;
  openAccount: () => void;
  closeAccount: () => void;
  loadUpdate: () => Promise<void>;
  onUpdateStatus: (status: UpdateStatus_Serialize) => void;
  onUpdateProgress: (progress: UpdateProgress) => void;
  checkUpdate: () => Promise<void>;
  installUpdate: () => Promise<void>;
  setUpdateNotesOpen: (open: "installed" | "pending" | null) => void;
  dismissWhatsNew: () => Promise<void>;
  loadExcluded: () => Promise<void>;
  includeAgain: (ids: string[]) => Promise<void>;
  loadAccount: () => Promise<void>;
  onAccountChanged: (status: AccountStatus_Serialize, notice: AccountNotice | null) => void;
  /** In the browser. `create` opens Central's sign-up form instead of its
   * sign-in; `provider` goes straight to Google, Discord or GitHub (B55). */
  signIn: (create: boolean, provider?: Provider) => Promise<void>;
  cancelSignIn: () => Promise<void>;
  /** The steps of a password sign-in in the app (B55). Each answers where it
   * stands; the screen keeps that, Rust keeps the password. */
  passwordSignIn: (email: string, password: string) => Promise<SignInStep_Serialize>;
  createAccount: (username: string, email: string, password: string, acceptTerms: boolean) => Promise<SignInStep_Serialize>;
  verifyEmail: (code: string) => Promise<SignInStep_Serialize>;
  /** False when the code could not be sent. */
  resendCode: () => Promise<boolean>;
  acceptTerms: () => Promise<SignInStep_Serialize>;
  twoFactor: (code: string, backup: boolean) => Promise<SignInStep_Serialize>;
  cancelPasswordSignIn: () => void;
  signOut: () => Promise<void>;
  copySignInLink: () => Promise<void>;

  boot: () => Promise<void>;
  scanThisPc: () => Promise<void>;
  skipMeasurement: () => Promise<void>;
  retryBeforeMeasurement: () => Promise<void>;
  applyWithoutMeasurement: () => Promise<void>;
  backToPlanFromMeasurement: () => void;
  retryAfterMeasurement: () => Promise<void>;
  openAfterReport: () => Promise<void>;
  setPlansView: (view: PlanKind) => void;
  setExcluded: (ids: string[], excluded: boolean) => Promise<void>;
  refreshPlan: () => Promise<void>;
  applyPlan: (kind: PlanKind, expectedRevision?: string) => Promise<void>;
  stopApply: () => Promise<void>;
  onApplyStarted: (run: Run_Serialize) => void;
  onApplyProgress: (progress: ApplyProgress) => void;
  checkWaiting: () => Promise<void>;
  setReopen: (on: boolean) => Promise<void>;
  restartNow: () => Promise<void>;
  signOutNow: () => Promise<void>;
  backToStart: () => Promise<void>;
  showRecoveredReport: () => Promise<void>;
  /** The report of a run that still waits, e.g. while BitLocker decrypts. */
  showWaitingReport: () => Promise<void>;
  openTab: (tab: Tab) => Promise<void>;
  loadHistory: () => Promise<void>;
  /** `force` reads again; without it a list read a minute ago is reused. */
  loadAutostart: (force?: boolean) => Promise<void>;
  setAutostart: (id: string, enabled: boolean) => Promise<void>;
  startRecording: () => Promise<void>;
  /** `force` reads again; without it a scan read recently is reused. */
  loadCleanup: (force?: boolean) => Promise<void>;
  toggleCleanup: (id: string, on: boolean) => void;
  /** Asks first when the selection has a cost. */
  askCleanup: () => void;
  runCleanup: () => Promise<void>;
  stopCleanup: () => Promise<void>;
  optimizeDrive: () => Promise<void>;
  onCleanupProgress: (progress: CleanupProgress) => void;
  /** Once a second while the drive is optimized; Windows reports no progress. */
  tickOptimize: () => void;
  onCleanupScanProgress: (progress: CleanupScanProgress_Serialize) => void;
  closeCleanupResult: () => Promise<void>;
  loadRestore: () => Promise<void>;
  /** Read back before it is shown as created (17 §3). */
  createPoint: (name: string) => Promise<void>;
  deletePoint: (sequence: number) => Promise<void>;
  openHistoryRun: (id: string) => Promise<void>;
  closeHistoryRun: () => void;
  askUndo: (run: string | null) => Promise<void>;
  undo: (run: string | null) => Promise<void>;
  undoTweak: (run: string, tweak: string, force: boolean) => Promise<void>;
  keepInPlans: (tweak: string) => Promise<void>;
  openExternal: (target: External) => Promise<void>;
  setOverlay: (overlay: Overlay | null) => void;
  pushToast: (text: string, action?: Toast["action"]) => void;
  pushFailure: (text: string) => void;
  dismissToast: (id: number) => void;
  onScanProgress: (progress: ScanProgress) => void;
  onMeasureProgress: (progress: MeasureProgress) => void;
  setCloseRequested: (requested: boolean) => void;
}

/** A rejected command is the engine's `CommandError`; anything else is a broken bridge. */
export function asCommandError(error: unknown): CommandError {
  if (typeof error === "object" && error !== null && "kind" in error) return error as CommandError;
  return { kind: "internal", message: String(error) };
}

function isCancelled(error: unknown): boolean {
  const commandError = asCommandError(error);
  return commandError.kind === "measure" && commandError.error.error === "cancelled";
}

function osOf(screen: Screen): OsInfo | null {
  return "os" in screen ? screen.os : null;
}

const PENDING: ItemStatus[] = ["pending_reboot", "pending_sign_out", "in_progress"];

export function updateBlocked(screen: Screen) {
  return BUSY.includes(screen.name) || screen.name === "waiting" ||
    (screen.name === "report" && pendingItems(screen.report.run).length > 0);
}

export function pendingItems(run: Run_Serialize) {
  return run.items.filter((i) => PENDING.includes(i.status));
}

/** The engine also checks; this only decides whether the measuring screen shows (06 §4.2). */
function wantsAfter(run: Run_Serialize): boolean {
  const { before, after } = run.measurements;
  const undone = run.undo.some((r) => r.status === "restored" || r.status === "restored_pending_reboot");
  return before !== null && before.status !== "skipped" && after === null && run.state === "completed" && pendingItems(run).length === 0 && !undone;
}

let toastId = 0;

export const useFlow = create<Flow>((set, get) => {
  const fail = (error: unknown) => {
    const commandError = asCommandError(error);
    console.error("command failed", commandError);
    set({ screen: { name: "failed", os: osOf(get().screen), error: commandError }, overlay: null });
  };

  /** The engine is busy with another task: nothing ran, so go back and say so. */
  const backIfBusy = (error: unknown, back: Screen, tab: Flow["tab"] = get().tab): boolean => {
    if (asCommandError(error).kind !== "task_running") return false;
    set({ screen: back, tab, overlay: null });
    get().pushFailure(en.errors.taskRunning);
    return true;
  };

  const fromStartup = (startup: Startup_Serialize): Screen => {
    switch (startup.state) {
      case "ready":
        return { name: "idle", os: startup.os, last: startup.last };
      case "recovered":
        return { name: "recovered", os: startup.os, runs: startup.runs };
      case "waiting":
        return { name: "waiting", os: startup.os, run: startup.run, checking: true, restart: null, error: null };
      default:
        return { name: "blocked", startup };
    }
  };

  /** A step that fails in IPC reads as a failed sign-in, never as silence. */
  const signInStep = async (run: () => Promise<SignInStep_Serialize>): Promise<SignInStep_Serialize> => {
    try {
      const step = await run();
      if (step.step === "done") set({ account: step.status });
      return step;
    } catch (error) {
      console.error("sign-in step failed", asCommandError(error));
      return { step: "failed", reason: "failed", message: null };
    }
  };

  const rebuildPlans = async (keepError: CommandError | null = null) => {
    const screen = get().screen;
    if (screen.name !== "plan_ready") return;
    const [plans, warnings] = await Promise.all([commands.buildPlans(), commands.planWarnings()]);
    const now = get().screen;
    if (now.name === "plan_ready") set({ screen: { ...now, plans, warnings, saving: false, stale: false, error: keepError } });
  };

  const markPlanStale = (error: CommandError | null = null) => {
    const now = get().screen;
    if (now.name === "plan_ready") set({ screen: { ...now, stale: true, saving: false, ...(error ? { error } : {}) } });
  };

  const runAfterMeasurement = async (os: OsInfo, run: Run_Serialize) => {
    set({ screen: { name: "after", os, run, progress: null, issue: null }, toasts: [] });
    try {
      const report = await commands.measureAfter(run.id);
      if (report) set({ screen: { name: "report", os, report } });
      else set({ screen: fromStartup(await commands.startupCheck()) });
    } catch (error) {
      const commandError = asCommandError(error);
      console.error("after measurement failed", commandError);
      set({ screen: { name: "after", os, run, progress: null, issue: { kind: "failed", error: commandError } } });
    }
  };

  /** After apply or confirmation: wait for a restart, measure, or report (07 §5.5–§5.7). */
  const finishRun = async (os: OsInfo, run: Run_Serialize) => {
    if (pendingItems(run).length > 0) {
      set({ screen: { name: "waiting", os, run, checking: false, restart: null, error: null } });
      return;
    }
    if (!wantsAfter(run)) {
      try {
        const report = await commands.report(run.id);
        if (report) set({ screen: { name: "report", os, report } });
        else set({ screen: fromStartup(await commands.startupCheck()) });
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("loading report after apply failed", commandError);
        set({ screen: { name: "after", os, run, progress: null, issue: { kind: "failed", error: commandError } } });
      }
      return;
    }
    await runAfterMeasurement(os, run);
  };

  const executeApply = async (planScreen: PlanReadyScreen, kind: PlanKind, revision: string, withMeasurement: boolean) => {
    const os = planScreen.os;
    set({ screen: { name: "applying", os, kind, run: null, statuses: {}, stopping: false }, overlay: null, toasts: [] });
    try {
      const run = await commands.apply(kind, [], revision, withMeasurement);
      await finishRun(os, run);
    } catch (error) {
      const commandError = asCommandError(error);
      if (commandError.kind === "apply" && commandError.error.error === "plan_changed") {
        set({ screen: { ...planScreen, saving: true, stale: true, error: commandError }, overlay: null });
        try {
          await rebuildPlans(commandError);
        } catch (refreshError) {
          markPlanStale(asCommandError(refreshError));
        }
        return;
      }
      if (backIfBusy(commandError, planScreen)) return;
      fail(commandError);
    }
  };

  const runBeforeMeasurement = async (planScreen: PlanReadyScreen, kind: PlanKind, revision: string) => {
    const os = planScreen.os;
    set({
      screen: { name: "measuring", os, planScreen, kind, revision, progress: null, issue: null },
      overlay: null,
      toasts: [],
    });
    try {
      const measurement = await commands.measure("before", revision);
      if (measurement.status === "disturbed") {
        set({
          screen: {
            name: "measuring",
            os,
            planScreen,
            kind,
            revision,
            progress: null,
            issue: {
              kind: "disturbed",
              discarded: measurement.conditions.samples_discarded,
              total: measurement.conditions.samples_total,
            },
          },
        });
        return;
      }
      if (measurement.status === "skipped") {
        set({
          screen: { name: "measuring", os, planScreen, kind, revision, progress: null, issue: { kind: "cancelled" } },
        });
        return;
      }
      await executeApply(planScreen, kind, revision, true);
    } catch (error) {
      if (backIfBusy(error, planScreen)) return;
      const issue: MeasureIssue = isCancelled(error)
        ? { kind: "cancelled" }
        : { kind: "failed", error: asCommandError(error) };
      if (issue.kind === "failed") console.error("before measurement failed", issue.error);
      set({
        screen: { name: "measuring", os, planScreen, kind, revision, progress: null, issue },
      });
    }
  };

  /** Everything an undo can change on screen is read again from the engine. */
  const refreshAfterUndo = async () => {
    const { screen, history } = get();
    if (screen.name === "report") {
      const report = await commands.report(screen.report.run.id);
      const now = get().screen;
      if (report && now.name === "report") set({ screen: { ...now, report } });
    }
    if (screen.name === "plan_ready") await rebuildPlans();
    if (screen.name === "waiting") set({ screen: fromStartup(await commands.startupCheck()) });
    if (history.data || history.open) {
      const data = await commands.history();
      const open = get().history.open;
      const report = open ? await commands.report(open.id) : null;
      set({ history: { data, error: null, open: open && { ...open, report, error: null } } });
    }
  };

  const undoFinished = async (result: UndoReport_Serialize, run: string | null, single: string | null) => {
    await refreshAfterUndo();
    const restored = single !== null && result.items.some((i) => i.tweak === single && i.status === "restored");
    if (restored && result.reboot === "none" && single) {
      set({ overlay: null });
      // A retired tweak is not deselected, so there is nothing to keep.
      get().pushToast(
        en.toast.restored(tweakTitle(single)),
        get().catalog[single]?.retired ? undefined : { label: en.toast.keep, run: () => void get().keepInPlans(single) },
      );
      return;
    }
    set({ overlay: { name: "undo_result", result, run, single } });
  };

  return {
    screen: { name: "booting" },
    tab: "optimize",
    history: { data: null, error: null, open: null },
    autostart: { data: null, error: null, loading: false, pending: [], starting: false },
    cleanup: { data: null, error: null, loading: false, scanning: null, selected: [], running: null, result: null },
    restore: { data: null, error: null, loading: false, creating: false, deleting: null, created: null },
    lastScan: null,
    catalog: {},
    overlay: null,
    undoingTweak: null,
    toasts: [],
    closeRequested: false,
    account: { state: "guest" },
    accountOpen: false,
    // Until the file is read: as if the welcome was shown, so nothing flashes.
    prefs: { measure: true, first_plan: "optimized", welcomed: true },
    version: null,
    excluded: { ids: null, error: null, saving: false },
    update: null,
    updatePct: null,
    whatsNew: null,
    updateNotesOpen: null,
    updateIssue: null,
    updateBusy: null,

    loadUpdate: async () => {
      const snapshot = get().update;
      await Promise.all([
        commands.updateStatus().then((status) => {
          if (get().update === snapshot) get().onUpdateStatus(status);
        }, (error: unknown) => {
          console.error("update status failed", asCommandError(error));
          if (!get().update) set({ updateIssue: en.update.failedBody });
        }),
        commands.updateWhatsNew().then((notes) => set({ whatsNew: notes }), (error: unknown) => {
          console.error("update notes failed", asCommandError(error));
        }),
      ]);
    },

    onUpdateStatus: (status) => {
      const sameBuild = get().update?.latest?.build_id === status.latest?.build_id;
      set({
        update: status,
        updateIssue: null,
        ...(status.state !== "downloading" || !sameBuild ? { updatePct: null } : {}),
        ...(!sameBuild && get().updateNotesOpen === "pending" ? { updateNotesOpen: null } : {}),
      });
    },

    onUpdateProgress: (progress) => {
      if (get().update?.state !== "downloading") return;
      set({ updatePct: progress.total > 0 ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null });
    },

    checkUpdate: async () => {
      const state = get().update?.state;
      if (get().updateBusy || state === "checking" || state === "downloading" || state === "installing") return;
      set({ updateBusy: "check", updateIssue: null });
      try {
        const status = await commands.updateCheck();
        get().onUpdateStatus(status);
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("update check failed", commandError);
        // The engine already moved the status to failed; refresh it.
        try {
          const status = await commands.updateStatus();
          get().onUpdateStatus(status);
          if (!status.error) {
            set({ updateIssue: commandError.kind === "task_running" ? en.errors.taskRunning : en.update.failedBody });
          }
        } catch {
          set({ updateIssue: en.update.failedBody });
        }
      } finally {
        set({ updateBusy: null });
      }
    },

    installUpdate: async () => {
      const { screen, overlay, updateBusy, update } = get();
      if (updateBusy || update?.state !== "ready" || !update.latest || overlay || updateBlocked(screen)) return;
      set({ updateBusy: "install", updateIssue: null });
      try {
        await commands.updateInstall(update.latest.build_id);
        // If this returns at all, the install never started (the app would
        // be closing). The engine restored the previous status.
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("update install failed", commandError);
        const reason = commandError.kind === "update" ? commandError.error.reason : null;
        try {
          get().onUpdateStatus(await commands.updateStatus());
        } catch {
          set({ update });
        }
        set({ updateIssue: reason === "run_waiting" ? en.update.runWaiting :
          reason === "task_running" ? en.errors.taskRunning :
          reason === "working" ? en.update.working : en.update.installFailed });
      } finally {
        set({ updateBusy: null });
      }
    },

    setUpdateNotesOpen: (open) => set({ updateNotesOpen: open }),

    dismissWhatsNew: async () => {
      set({ whatsNew: null, updateNotesOpen: null });
      try {
        await commands.updateWhatsNewDismiss();
      } catch (error) {
        console.error("dismissing the notes failed", asCommandError(error));
      }
    },

    setPrefs: async (patch) => {
      const prefs = { ...get().prefs, ...patch };
      set({ prefs });
      try {
        await commands.setUiPrefs(prefs);
      } catch (error) {
        console.error("saving the settings failed", asCommandError(error));
        get().pushFailure(en.settings.saveFailed);
      }
    },

    openAccount: () => {
      // While the engine works the pages stay put, so the sign-in starts at once.
      if (BUSY.includes(get().screen.name)) void get().signIn(false);
      else set({ accountOpen: true, overlay: null });
    },

    closeAccount: () => set({ accountOpen: false }),

    loadExcluded: async () => {
      set({ excluded: { ...get().excluded, error: null } });
      try {
        set({ excluded: { ids: await commands.excluded(), error: null, saving: false } });
      } catch (error) {
        set({ excluded: { ...get().excluded, error: asCommandError(error), saving: false } });
      }
    },

    includeAgain: async (ids) => {
      if (get().excluded.saving || ids.length === 0) return;
      set({ excluded: { ...get().excluded, saving: true, error: null } });
      markPlanStale();
      try {
        const updated = await commands.setExcluded(ids, false);
        set({ excluded: { ids: updated, error: null, saving: false } });
        await rebuildPlans();
      } catch (error) {
        const commandError = asCommandError(error);
        set({ excluded: { ...get().excluded, error: commandError, saving: false } });
        markPlanStale(commandError);
      }
    },

    loadAccount: async () => {
      try {
        set({ account: await commands.accountStatus() });
      } catch (error) {
        console.error("account status failed", asCommandError(error));
      }
    },

    onAccountChanged: (status, notice) => {
      set({ account: status });
      if (notice === "sign_in_failed") get().pushFailure(en.account.signInFailed);
      if (notice === "signed_out") get().pushToast(en.account.signedOut);
      if (notice === "signed_out_offline") get().pushToast(en.account.signedOutOffline);
    },

    signIn: async (create, provider) => {
      try {
        set({ account: await commands.signIn(create, provider ?? null) });
      } catch (error) {
        console.error("sign-in failed", asCommandError(error));
        get().pushFailure(en.account.signInFailed);
      }
    },

    cancelSignIn: async () => {
      await commands.cancelSignIn().catch((error: unknown) => console.error("cancel sign-in failed", error));
    },

    passwordSignIn: (email, password) => signInStep(() => commands.passwordSignIn(email, password)),

    createAccount: (username, email, password, acceptTerms) =>
      signInStep(() => commands.createAccount(username, email, password, acceptTerms)),

    verifyEmail: (code) => signInStep(() => commands.verifyEmail(code)),

    resendCode: async () => {
      try {
        await commands.resendCode();
        return true;
      } catch (error) {
        console.error("sending a new code failed", asCommandError(error));
        return false;
      }
    },

    acceptTerms: () => signInStep(() => commands.acceptTerms()),

    twoFactor: (code, backup) => signInStep(() => commands.twoFactor(code, backup)),

    cancelPasswordSignIn: () => {
      commands.cancelPasswordSignIn().catch((error: unknown) => console.error("cancelling the sign-in failed", error));
    },

    signOut: async () => {
      try {
        set({ account: await commands.signOut() });
      } catch (error) {
        console.error("sign-out failed", asCommandError(error));
      }
    },

    copySignInLink: async () => {
      try {
        await commands.copySignInLink();
        get().pushToast(en.account.linkCopied);
      } catch (error) {
        console.error("copying the sign-in link failed", asCommandError(error));
      }
    },

    boot: async () => {
      set({ screen: { name: "booting" }, overlay: null, tab: "optimize" });
      try {
        await commands.launchRun();
        const [startup, info, prefs, app] = await Promise.all([commands.startupCheck(), commands.catalogInfo(), commands.uiPrefs(), commands.appInfo()]);
        const screen = fromStartup(startup);
        const quarantined = "quarantined" in startup ? startup.quarantined.length : 0;
        // B44: the sign-in screen shows once, the first time the app reaches the start screen.
        const welcome = screen.name === "idle" && !prefs.welcomed;
        set({ screen, catalog: Object.fromEntries(info.map((t) => [t.id, t])), prefs, version: app.version, accountOpen: welcome });
        if (welcome) void get().setPrefs({ welcomed: true });
        if (quarantined > 0) get().pushFailure(en.toast.damagedRuns(quarantined));
        const off = await commands.clocksTurnedOff().catch((error: unknown) => {
          console.error("the overclock notice could not be read", asCommandError(error));
          return [];
        });
        if (off.length > 0) get().pushFailure(en.toast.overclockOff);
        if (screen.name === "waiting") await get().checkWaiting();
      } catch (error) {
        fail(error);
      }
    },

    scanThisPc: async () => {
      const { screen: before, tab } = get();
      const os = osOf(before);
      if (!os) return;
      set({ screen: { name: "scanning", os, progress: null }, tab: "optimize", accountOpen: false, overlay: null, toasts: [] });
      try {
        const scan = await commands.scan();
        set({ lastScan: scan });
        const [plans, warnings] = await Promise.all([commands.buildPlans(), commands.planWarnings()]);
        set({ screen: { name: "plan_ready", os, scan, plans, warnings, view: get().prefs.first_plan, saving: false, stale: false, error: null } });
      } catch (error) {
        if (backIfBusy(error, before, tab)) return;
        fail(error);
      }
    },

    skipMeasurement: async () => {
      try {
        await commands.cancelMeasure();
      } catch (error) {
        const screen = get().screen;
        if (screen.name === "measuring") {
          set({ screen: { ...screen, progress: null, issue: { kind: "failed", error: asCommandError(error) } } });
        } else if (screen.name === "after") {
          set({ screen: { ...screen, progress: null, issue: { kind: "failed", error: asCommandError(error) } } });
        } else {
          fail(error);
        }
      }
    },

    retryBeforeMeasurement: async () => {
      const screen = get().screen;
      if (screen.name !== "measuring" || screen.issue === null) return;
      await runBeforeMeasurement(screen.planScreen, screen.kind, screen.revision);
    },

    applyWithoutMeasurement: async () => {
      const screen = get().screen;
      if (screen.name !== "measuring" || screen.issue === null) return;
      await executeApply(screen.planScreen, screen.kind, screen.revision, false);
    },

    backToPlanFromMeasurement: () => {
      const screen = get().screen;
      if (screen.name !== "measuring" || screen.issue === null) return;
      set({ screen: screen.planScreen, overlay: null });
    },

    retryAfterMeasurement: async () => {
      const screen = get().screen;
      if (screen.name !== "after" || screen.issue === null) return;
      await runAfterMeasurement(screen.os, screen.run);
    },

    openAfterReport: async () => {
      const screen = get().screen;
      if (screen.name !== "after" || screen.issue === null) return;
      try {
        const report = await commands.report(screen.run.id);
        if (report) set({ screen: { name: "report", os: screen.os, report } });
        else set({ screen: fromStartup(await commands.startupCheck()) });
      } catch (error) {
        set({ screen: { ...screen, issue: { kind: "failed", error: asCommandError(error) } } });
      }
    },

    setPlansView: (view) => {
      const screen = get().screen;
      if (screen.name === "plan_ready") set({ screen: { ...screen, view } });
    },

    setExcluded: async (ids, excluded) => {
      const screen = get().screen;
      if (screen.name !== "plan_ready" || screen.saving || ids.length === 0) return;
      set({ screen: { ...screen, saving: true, stale: true, error: null } });
      try {
        const updated = await commands.setExcluded(ids, excluded);
        if (get().excluded.ids !== null) set({ excluded: { ...get().excluded, ids: updated, error: null } });
        await rebuildPlans();
      } catch (error) {
        markPlanStale(asCommandError(error));
      }
    },

    refreshPlan: async () => {
      const screen = get().screen;
      if (screen.name !== "plan_ready" || screen.saving) return;
      set({ screen: { ...screen, saving: true, error: null } });
      try {
        await rebuildPlans();
      } catch (error) {
        markPlanStale(asCommandError(error));
      }
    },

    applyPlan: async (kind, expectedRevision) => {
      const screen = get().screen;
      if (screen.name !== "plan_ready" || screen.saving || screen.stale || get().excluded.saving) return;
      const plan = planOf(screen.plans, kind);
      if (plan.summary.changes === 0) return;
      if (addsNothing(screen.plans, kind)) return;
      if (expectedRevision !== undefined && plan.revision !== expectedRevision) return;
      if (get().prefs.measure) {
        await runBeforeMeasurement(screen, kind, plan.revision);
      } else {
        await executeApply(screen, kind, plan.revision, false);
      }
    },

    stopApply: async () => {
      const screen = get().screen;
      if (screen.name !== "applying") return;
      set({ screen: { ...screen, stopping: true } });
      try {
        await commands.cancelApply();
      } catch (error) {
        fail(error);
      }
    },

    onApplyStarted: (run) => {
      const screen = get().screen;
      if (screen.name === "applying") set({ screen: { ...screen, run } });
    },

    onApplyProgress: (progress) => {
      const screen = get().screen;
      if (screen.name === "applying") set({ screen: { ...screen, statuses: { ...screen.statuses, [progress.tweak]: progress.status } } });
    },

    checkWaiting: async () => {
      const screen = get().screen;
      if (screen.name !== "waiting") return;
      set({ screen: { ...screen, checking: true, error: null } });
      try {
        const confirmation = await commands.confirmRun(screen.run.id);
        if (pendingItems(confirmation.run).length === 0) {
          await finishRun(screen.os, confirmation.run);
          return;
        }
        set({ screen: { ...screen, run: confirmation.run, restart: confirmation.restart, checking: false, error: null } });
      } catch (error) {
        set({ screen: { ...screen, checking: false, error: asCommandError(error) } });
      }
    },

    setReopen: async (on) => {
      const screen = get().screen;
      if (screen.name !== "waiting") return;
      try {
        const reopen = await commands.setReopenAfterRestart(screen.run.id, on);
        const now = get().screen;
        if (now.name === "waiting") set({ screen: { ...now, run: { ...now.run, reopen }, error: null } });
      } catch (error) {
        const now = get().screen;
        if (now.name === "waiting") set({ screen: { ...now, error: asCommandError(error) } });
      }
    },

    restartNow: async () => {
      try {
        await commands.restartNow();
      } catch (error) {
        const screen = get().screen;
        if (screen.name === "waiting") set({ screen: { ...screen, error: asCommandError(error) } });
        else set({ overlay: { name: "undo_failed", error: asCommandError(error) } });
      }
    },

    signOutNow: async () => {
      try {
        await commands.signOutNow();
      } catch (error) {
        const screen = get().screen;
        if (screen.name === "waiting") set({ screen: { ...screen, error: asCommandError(error) } });
        else set({ overlay: { name: "undo_failed", error: asCommandError(error) } });
      }
    },

    backToStart: async () => {
      try {
        set({ screen: fromStartup(await commands.startupCheck()), tab: "optimize", overlay: null });
      } catch (error) {
        fail(error);
      }
    },

    showRecoveredReport: async () => {
      const screen = get().screen;
      if (screen.name !== "recovered" || !screen.runs[0]) return;
      try {
        const report = await commands.report(screen.runs[0].id);
        if (report) set({ screen: { name: "report", os: screen.os, report } });
        else await get().backToStart();
      } catch (error) {
        fail(error);
      }
    },

    showWaitingReport: async () => {
      const screen = get().screen;
      if (screen.name !== "waiting") return;
      try {
        const report = await commands.report(screen.run.id);
        if (report) set({ screen: { name: "report", os: screen.os, report } });
      } catch (error) {
        set({ screen: { ...screen, error: asCommandError(error) } });
      }
    },

    openTab: async (tab) => {
      set({ tab, overlay: null, accountOpen: false });
      if (tab === "settings") await get().loadExcluded();
      if (tab === "startup") await get().loadAutostart();
      if (tab === "restore") await get().loadRestore();
      if (tab === "history") {
        set({ history: { ...get().history, open: null } });
        await get().loadHistory();
      }
    },

    loadAutostart: async (force = false) => {
      if (get().autostart.loading) return;
      set({ autostart: { ...get().autostart, loading: true, error: null } });
      try {
        const data = await commands.autostartList(force);
        set({ autostart: { ...get().autostart, data, loading: false } });
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("startup apps could not be read", commandError);
        set({ autostart: { ...get().autostart, error: commandError, loading: false } });
      }
    },

    setAutostart: async (id, enabled) => {
      const state = get().autostart;
      const entry = state.data?.entries.find((e) => e.id === id);
      if (!entry || state.pending.includes(id)) return;
      set({ autostart: { ...state, pending: [...state.pending, id] } });
      const done = (update: (data: AutostartList_Serialize) => AutostartList_Serialize) => {
        const now = get().autostart;
        set({ autostart: { ...now, data: now.data ? update(now.data) : now.data, pending: now.pending.filter((p) => p !== id) } });
      };
      try {
        const confirmed = await commands.autostartSet(id, enabled);
        done((data) => ({ ...data, entries: data.entries.map((e) => (e.id === id ? { ...e, enabled: confirmed } : e)) }));
        // All in reads startup apps, so a plan on screen no longer matches Windows.
        markPlanStale();
        get().pushToast(confirmed ? en.startup.turnedOn(entry.name) : en.startup.turnedOff(entry.name));
      } catch (error) {
        console.error("startup app could not be changed", id, asCommandError(error));
        done((data) => data);
        get().pushFailure(en.startup.failed(entry.name));
      }
    },

    startRecording: async () => {
      if (get().autostart.starting) return;
      set({ autostart: { ...get().autostart, starting: true } });
      try {
        const recorder = await commands.autostartStartRecording();
        const now = get().autostart;
        set({ autostart: { ...now, starting: false, data: now.data ? { ...now.data, record: { ...now.data.record, recorder } } : now.data } });
        if (recorder === "running") get().pushToast(en.startup.record.started);
        else if (recorder === "restart_pending") get().pushToast(en.startup.record.turnedOn);
        else get().pushFailure(en.startup.record.startFailed);
      } catch (error) {
        console.error("the recorder could not be started", asCommandError(error));
        set({ autostart: { ...get().autostart, starting: false } });
        get().pushFailure(en.startup.record.startFailed);
      }
    },

    loadCleanup: async (force = false) => {
      if (get().cleanup.loading) return;
      set({ cleanup: { ...get().cleanup, loading: true, scanning: { done: 0, total: 0, found: [] }, error: null } });
      try {
        const data = await commands.cleanupScan(force);
        const remembered = readCleanupChoice();
        const offered = new Set(data.items.map((i) => i.id));
        const selected = remembered ? remembered.filter((id) => offered.has(id)) : data.items.filter((i) => i.preselected).map((i) => i.id);
        set({ cleanup: { ...get().cleanup, data, selected, loading: false, scanning: null } });
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("cleanup could not be measured", commandError);
        set({ cleanup: { ...get().cleanup, error: commandError, loading: false, scanning: null } });
      }
    },

    toggleCleanup: (id, on) => {
      const state = get().cleanup;
      if (state.running) return;
      const selected = on ? [...new Set([...state.selected, id])] : state.selected.filter((s) => s !== id);
      saveCleanupChoice(selected);
      set({ cleanup: { ...state, selected } });
    },

    askCleanup: () => {
      const state = get().cleanup;
      const costly = state.data?.items.some((i) => i.cost !== null && state.selected.includes(i.id));
      if (costly) set({ overlay: { name: "confirm_cleanup" } });
      else void get().runCleanup();
    },

    runCleanup: async () => {
      const state = get().cleanup;
      if (state.running || !state.data) return;
      // What Windows found nothing in is not run.
      const ids = state.data.items.filter((i) => i.bytes !== 0 && state.selected.includes(i.id)).map((i) => i.id);
      if (ids.length === 0) return;
      set({ overlay: null, cleanup: { ...state, running: { mode: "clean", ids, current: 0, outcomes: {}, stopping: false }, result: null, error: null } });
      try {
        const result = await commands.cleanupRun(ids);
        set({ cleanup: { ...get().cleanup, running: null, result } });
      } catch (error) {
        console.error("cleanup failed", asCommandError(error));
        set({ cleanup: { ...get().cleanup, running: null, error: asCommandError(error) } });
        get().pushFailure(en.cleanup.failed);
      }
    },

    stopCleanup: async () => {
      const running = get().cleanup.running;
      if (running?.mode !== "clean" || running.stopping) return;
      set({ cleanup: { ...get().cleanup, running: { ...running, stopping: true } } });
      try {
        await commands.cancelCleanup();
      } catch (error) {
        console.error("cleanup could not be stopped", asCommandError(error));
      }
    },

    optimizeDrive: async () => {
      const state = get().cleanup;
      if (state.running || !state.data) return;
      set({ cleanup: { ...state, running: { mode: "optimize", action: state.data.drive.action, elapsed: 0 }, result: null, error: null } });
      try {
        const result = await commands.cleanupOptimize();
        set({ cleanup: { ...get().cleanup, running: null, result } });
      } catch (error) {
        console.error("the drive could not be optimized", asCommandError(error));
        set({ cleanup: { ...get().cleanup, running: null, error: asCommandError(error) } });
        get().pushFailure(en.cleanup.drive.failed);
      }
    },

    tickOptimize: () => {
      const running = get().cleanup.running;
      if (running?.mode === "optimize") set({ cleanup: { ...get().cleanup, running: { ...running, elapsed: running.elapsed + 1 } } });
    },

    onCleanupProgress: (progress) => {
      const running = get().cleanup.running;
      if (running?.mode !== "clean") return;
      const outcomes = progress.outcome ? { ...running.outcomes, [progress.id]: progress.outcome } : running.outcomes;
      set({ cleanup: { ...get().cleanup, running: { ...running, current: progress.index, outcomes } } });
    },

    onCleanupScanProgress: (progress) => {
      const scanning = get().cleanup.scanning;
      if (!scanning) return;
      const found = progress.item ? [...scanning.found, progress.item] : scanning.found;
      set({ cleanup: { ...get().cleanup, scanning: { done: progress.done, total: progress.total, found } } });
    },

    closeCleanupResult: async () => {
      set({ cleanup: { ...get().cleanup, result: null } });
      await get().loadCleanup();
    },

    loadHistory: async () => {
      set({ history: { ...get().history, error: null } });
      try {
        const data = await commands.history();
        set({ history: { ...get().history, data, error: null } });
      } catch (error) {
        set({ history: { ...get().history, error: asCommandError(error) } });
      }
    },

    loadRestore: async () => {
      const state = get().restore;
      if (state.loading || state.creating || state.deleting !== null) return;
      set({ restore: { ...state, loading: true, error: null, created: null } });
      try {
        const data = await commands.restorePointsList();
        set({ restore: { ...get().restore, data, loading: false } });
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("restore points could not be read", commandError);
        set({ restore: { ...get().restore, error: commandError, loading: false } });
      }
    },

    createPoint: async (name) => {
      if (get().restore.creating) return;
      set({ restore: { ...get().restore, creating: true, error: null, created: null } });
      try {
        const { point, list } = await commands.restorePointCreate(name);
        set({ overlay: null, restore: { ...get().restore, data: list, creating: false, created: point } });
        if (point.outcome === "created") get().pushToast(en.restore.created);
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("restore point could not be created", commandError);
        set({ overlay: null, restore: { ...get().restore, creating: false, error: commandError } });
        get().pushFailure(en.restore.createFailed);
      }
    },

    deletePoint: async (sequence) => {
      const state = get().restore;
      const point = state.data?.points.find((p) => p.sequence === sequence);
      if (!point || state.deleting !== null) return;
      const name = point.name || en.restore.unnamed;
      set({ overlay: null, restore: { ...state, deleting: sequence, error: null, created: null } });
      try {
        const data = await commands.restorePointDelete(sequence);
        set({ restore: { ...get().restore, data, deleting: null } });
        get().pushToast(en.restore.deleted(name));
      } catch (error) {
        const commandError = asCommandError(error);
        console.error("restore point could not be deleted", sequence, commandError);
        set({ restore: { ...get().restore, deleting: null, error: commandError } });
        get().pushFailure(en.restore.deleteFailed(name));
      }
    },

    openHistoryRun: async (id) => {
      set({ tab: "history", overlay: null, history: { ...get().history, open: { id, report: null, error: null } } });
      try {
        const report = await commands.report(id);
        const open = get().history.open;
        if (open?.id !== id) return;
        if (report) set({ history: { ...get().history, open: { ...open, report } } });
        else set({ history: { ...get().history, open: { ...open, error: { kind: "internal", message: en.report.missing } } } });
      } catch (error) {
        const open = get().history.open;
        if (open?.id === id) set({ history: { ...get().history, open: { ...open, error: asCommandError(error) } } });
      }
    },

    closeHistoryRun: () => {
      set({ history: { ...get().history, open: null } });
      void get().loadHistory();
    },

    askUndo: async (run) => {
      try {
        if (run) {
          const report = await commands.report(run);
          if (!report) return;
          set({ overlay: { name: "confirm_undo", run, undoable: report.owned.undoable, irreversible: report.owned.irreversible.length } });
        } else {
          const history = await commands.history();
          const owned = Object.values(history.owned).filter((o) => o !== undefined);
          set({
            overlay: {
              name: "confirm_undo",
              run: null,
              undoable: owned.flatMap((o) => o.undoable),
              irreversible: owned.reduce((n, o) => n + o.irreversible.length, 0),
            },
          });
        }
      } catch (error) {
        set({ overlay: { name: "undo_failed", error: asCommandError(error) } });
      }
    },

    undo: async (run) => {
      set({ overlay: { name: "undoing" } });
      try {
        const result = run ? await commands.undo(run, null, false) : await commands.undoAll();
        await undoFinished(result, run, null);
      } catch (error) {
        set({ overlay: { name: "undo_failed", error: asCommandError(error) } });
      }
    },

    undoTweak: async (run, tweak, force) => {
      if (get().undoingTweak) return;
      set({ undoingTweak: tweak, overlay: force ? { name: "undoing" } : get().overlay });
      try {
        const result = await commands.undo(run, [tweak], force);
        await undoFinished(result, run, tweak);
      } catch (error) {
        set({ overlay: { name: "undo_failed", error: asCommandError(error) } });
      } finally {
        set({ undoingTweak: null });
      }
    },

    keepInPlans: async (tweak) => {
      markPlanStale();
      try {
        const updated = await commands.setExcluded([tweak], false);
        if (get().excluded.ids !== null) set({ excluded: { ...get().excluded, ids: updated, error: null } });
        get().pushToast(en.toast.kept(tweakTitle(tweak)));
        await rebuildPlans();
      } catch (error) {
        const commandError = asCommandError(error);
        markPlanStale(commandError);
        set({ overlay: { name: "undo_failed", error: commandError } });
      }
    },

    openExternal: async (target) => {
      try {
        await commands.openExternal(target);
      } catch (error) {
        console.error("opening failed", asCommandError(error));
        get().pushFailure(en.toast.openFailed);
      }
    },

    setOverlay: (overlay) => set({ overlay }),

    pushToast: (text, action) => set({ toasts: [...get().toasts, { id: ++toastId, text, action }].slice(-2) }),
    pushFailure: (text) => set({ toasts: [...get().toasts, { id: ++toastId, text, failed: true }].slice(-2) }),

    dismissToast: (id) => set({ toasts: get().toasts.filter((t) => t.id !== id) }),

    onScanProgress: (progress) => {
      const screen = get().screen;
      if (screen.name === "scanning") set({ screen: { ...screen, progress } });
    },

    onMeasureProgress: (progress) => {
      const screen = get().screen;
      if ((screen.name === "measuring" || screen.name === "after") && screen.issue === null) {
        set({ screen: { ...screen, progress } });
      }
    },

    setCloseRequested: (requested) => set({ closeRequested: requested }),
  };
});

const CLEANUP_CHOICE = "ossi.cleanup.selected";

/** The categories chosen last time on this PC (16 §9), or null the first time. */
function readCleanupChoice(): string[] | null {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(CLEANUP_CHOICE) ?? "null");
    return Array.isArray(stored) && stored.every((id) => typeof id === "string") ? stored : null;
  } catch (error) {
    console.warn("the cleanup choice could not be read", error);
    return null;
  }
}

function saveCleanupChoice(ids: string[]) {
  try {
    window.localStorage.setItem(CLEANUP_CHOICE, JSON.stringify(ids));
  } catch (error) {
    console.warn("the cleanup choice could not be saved", error);
  }
}
