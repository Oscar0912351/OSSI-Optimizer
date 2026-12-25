import type { AccountStatus_Serialize, ItemStatus, MeasureProgress, Owned, Plan_Serialize, RunReport_Serialize, Run_Serialize, ScanResult_Serialize } from "../shared/bindings";
import { appSize, duration, planName } from "../shared/format";
import { en } from "../shared/i18n/en";
import type { DialModel, Seg } from "../shared/ui/Dial";
import { bucketOf, reportSummary } from "../screens/report/status";
import { planOutcome } from "../screens/plans/planText";
import { impactSeg, sortEntries } from "../screens/startup/Startup";
import { cleanupName, freed, isClean, itemSeg, outcomeSeg, selectedBytes } from "../screens/cleanup/Cleanup";
import { pointName, pointSeg } from "../screens/restore/Restore";
import type { AutostartState, CleanupState, HistoryState, Page, RestoreState, Screen } from "./store";

/** The scan steps, in the order the engine reports them (02 §8). */
export const SCAN_STEPS = Object.keys(en.scan.steps) as (keyof typeof en.scan.steps)[];

const repeat = (seg: Seg, n: number): Seg[] => Array.from({ length: Math.max(0, n) }, () => seg);
const label = (...parts: (string | undefined)[]) => parts.filter(Boolean).join(" ");

/** One segment per setting (tweak); what is switched off is dark (task 10). */
export function planSegs(plan: Plan_Serialize): Seg[] {
  return plan.items.map((item) => {
    if (!item.selected) return "dim";
    return item.costs.includes("irreversible") || item.costs.includes("security") ? "red" : "ember";
  });
}

/** How a change in a run shows on the ring: white while written, green once read back. */
export function statusSeg(status: ItemStatus): Seg {
  switch (status) {
    case "applied":
      return "ok";
    case "writing":
      return "hot";
    case "pending_reboot":
    case "pending_sign_out":
    case "in_progress":
      return "wait";
    case "failed":
    case "failed_not_restored":
    case "reverted":
    case "not_effective":
      return "red";
    default:
      return "dim";
  }
}

/** How a setting shows once the run is over: undone and superseded are dark again. */
export function reportSeg(run: Run_Serialize, item: Run_Serialize["items"][number], owned?: Owned): Seg {
  switch (bucketOf(run, item, owned)) {
    case "applied":
      return "ok";
    case "problems":
      return "red";
    case "waiting":
      return "wait";
    default:
      return "dim";
  }
}

function runDial(run: Run_Serialize, statuses?: Record<string, ItemStatus>, live = false): DialModel {
  const status = (tweak: string, own: ItemStatus) => statuses?.[tweak] ?? own;
  const verified = run.items.filter((i) => status(i.tweak, i.status) === "applied").length;
  const unit = en.applying.verifiedOf(run.items.length);
  const done = run.items.filter((i) => {
    const s = status(i.tweak, i.status);
    return s !== "pending" && s !== "writing";
  }).length;
  return {
    layout: "side",
    tone: "ember",
    segs: run.items.map((i) => statusSeg(status(i.tweak, i.status))),
    center: { kind: "count", value: String(verified), unit },
    label: label(String(verified), unit),
    progress: live ? { now: done, max: Math.max(1, run.items.length), text: label(String(verified), unit) } : undefined,
  };
}

function reportDial(report: RunReport_Serialize): DialModel {
  const run = report.run;
  const sum = reportSummary(report);
  const segs = run.items.map((i) => reportSeg(run, i, report.owned));
  const unit = sum.hasPostRunChanges ? en.report.trackedOf(sum.total) : en.report.verifiedOf(sum.total);
  const tone: DialModel["tone"] =
    sum.problems > 0 && sum.tracked === 0
      ? "red"
      : sum.tracked === 0 && sum.problems === 0 && sum.waiting === 0
        ? "dark"
        : "ember";
  return {
    layout: "side",
    tone,
    segs,
    center: { kind: "count", value: String(sum.tracked), unit },
    label: label(String(sum.tracked), unit),
  };
}

/** The countdown of a measurement: the outer marks go out one by one, nothing else moves. */
function countdownDial(title: string, progress: MeasureProgress | null, fallback: number | null, span: number): DialModel {
  const remaining = progress?.remaining_s ?? fallback;
  const lit = remaining === null ? 0 : Math.max(0, Math.min(60, Math.round((remaining / span) * 60)));
  const elapsed = remaining === null ? 0 : Math.max(0, Math.min(span, span - remaining));
  const base = { layout: "center", tone: "quiet", ticks: { total: 60, lit } } as const;
  if (progress?.step === "finishing") {
    return {
      ...base,
      center: { kind: "count", label: title, value: en.measure.finishing, long: true },
      label: label(title, en.measure.finishing),
      progress: { now: span, max: span, text: en.measure.finishing },
    };
  }
  if (remaining === null) {
    return {
      ...base,
      center: { kind: "count", label: title, value: en.common.dash, long: true },
      label: title,
      progress: { now: 0, max: span, text: title },
    };
  }
  if (remaining >= 60) {
    return {
      ...base,
      center: { kind: "count", label: title, value: duration(remaining), long: true },
      label: label(title, duration(remaining)),
      progress: { now: elapsed, max: span, text: label(duration(remaining)) },
    };
  }
  const unit = en.measure.seconds(remaining);
  return {
    ...base,
    center: { kind: "count", label: title, value: String(remaining), unit },
    label: label(title, String(remaining), unit),
    progress: { now: elapsed, max: span, text: label(String(remaining), unit) },
  };
}

const QUIET: DialModel = { layout: "side", tone: "dark", center: { kind: "empty" }, label: en.app.name };

function historyDial(history: HistoryState): DialModel {
  if (history.open) return history.open.report ? reportDial(history.open.report) : QUIET;
  const data = history.data;
  if (!data || history.error) return QUIET;
  if (data.runs.length === 0 && (data.cleanups ?? []).length === 0) {
    return { layout: "center", tone: "dark", center: { kind: "message", title: en.history.emptyTitle, meta: en.history.emptyBody }, label: en.history.emptyTitle };
  }
  const owned = Object.values(data.owned).filter((o) => o !== undefined);
  const undoable = owned.reduce((n, o) => n + o.undoable.length, 0);
  const irreversible = owned.reduce((n, o) => n + o.irreversible.length, 0);
  return {
    layout: "side",
    tone: undoable > 0 ? "ember" : "dark",
    segs: [...repeat("ok", undoable), ...repeat("dim", irreversible)],
    center: { kind: "count", value: String(undoable), unit: en.history.canBeUndone },
    label: label(String(undoable), en.history.canBeUndone),
  };
}

/** Plan 15: one segment per startup app in the list's order, coloured by its impact at sign-in; off is dark. */
function startupDial(autostart: AutostartState): DialModel {
  const data = autostart.data;
  if (!data) return QUIET;
  if (data.entries.length === 0) {
    return { layout: "center", tone: "dark", center: { kind: "message", title: en.startup.emptyTitle, meta: en.startup.emptyBody }, label: en.startup.emptyTitle };
  }
  const sorted = sortEntries(data.entries);
  const on = sorted.filter((e) => e.enabled);
  const unit = en.startup.startOf(sorted.length);
  return {
    layout: "side",
    tone: on.length > 0 ? "ember" : "dark",
    segs: [...on, ...sorted.filter((e) => !e.enabled)].map(impactSeg),
    center: { kind: "count", value: String(on.length), unit },
    label: label(String(on.length), unit),
  };
}

/** Plan 16: one segment per category that has something to remove; while it runs, one per chosen category. */
function cleanupDial(cleanup: CleanupState, scan: () => void): DialModel {
  const running = cleanup.running;
  if (running?.mode === "optimize") {
    // Windows reports no progress: the marks sweep once a minute and the centre counts the time it has run.
    const time = duration(running.elapsed);
    return {
      layout: "center",
      tone: "ember",
      ticks: { total: 120, lit: ((running.elapsed * 2) % 120) + 1 },
      center: { kind: "count", value: time, unit: en.cleanup.drive.elapsed, label: en.cleanup.drive.running, long: true },
      label: label(en.cleanup.drive.running, en.cleanup.drive.elapsed, time),
    };
  }
  if (running) {
    const done = Object.keys(running.outcomes).length;
    const unit = en.cleanup.running.of(done, running.ids.length);
    const current = running.ids[running.current];
    return {
      layout: "side",
      tone: "ember",
      segs: running.ids.map((id, i): Seg => (running.outcomes[id] ? outcomeSeg(running.outcomes[id]) : i === running.current ? "hot" : "dim")),
      center: { kind: "count", value: String(done), unit },
      label: label(en.cleanup.running.title, unit),
      progress: { now: done, max: Math.max(1, running.ids.length), text: current ? en.cleanup.running.now(cleanupName(current)) : unit },
    };
  }
  if (cleanup.result) {
    const record = cleanup.result;
    const gained = freed(record);
    const failed = record.optimize ? record.optimize.outcome.outcome !== "done" : record.items.some((i) => i.outcome.outcome === "failed");
    if (record.optimize) {
      const title = failed ? en.cleanup.drive.failed : en.cleanup.drive.done;
      const meta = en.cleanup.drive.what[record.optimize.action](record.drive);
      return { layout: "center", tone: failed ? "red" : "ok", full: failed ? "red" : "ok", center: { kind: "message", icon: failed ? "stop" : "check", title, meta }, label: label(title, meta) };
    }
    const value = gained !== null && gained > 0 ? appSize(gained) : en.common.dash;
    return {
      layout: "side",
      tone: failed ? "red" : "ok",
      segs: record.items.map((i) => outcomeSeg(i.outcome)),
      center: { kind: "count", value, unit: en.cleanup.result.freed + " " + record.drive, long: true },
      label: label(value, en.cleanup.result.freed, record.drive),
    };
  }
  const scanning = cleanup.scanning;
  if (scanning) {
    // Live: each category lights up the moment Windows has measured it; the newest is white.
    const found = scanning.found.reduce((n, i) => n + (i.bytes ?? 0), 0);
    const value = found > 0 ? appSize(found) : en.common.dash;
    const lit = scanning.found.map((i, n): Seg => (n === scanning.found.length - 1 ? "hot" : (i.bytes ?? 0) > 0 ? "ember" : "dim"));
    const checked = en.cleanup.scanning.of(scanning.done, scanning.total);
    return {
      layout: "side",
      tone: "ember",
      segs: [...lit, ...repeat("dim", scanning.total - scanning.done)],
      center: { kind: "count", value, unit: en.cleanup.scanning.found, long: true },
      label: label(value, en.cleanup.scanning.found),
      progress: { now: scanning.done, max: Math.max(1, scanning.total), text: checked },
    };
  }
  const data = cleanup.data;
  if (!data && !cleanup.error) {
    const idle = en.cleanup.idle;
    return { layout: "center", tone: "ember", full: "ember", center: { kind: "action", title: idle.cta, meta: idle.meta, run: scan }, label: idle.cta };
  }
  if (!data) return QUIET;
  const dirty = data.items.filter((i) => !isClean(i));
  if (dirty.length === 0) {
    return { layout: "center", tone: "dark", center: { kind: "message", title: en.cleanup.emptyTitle, meta: en.cleanup.emptyBody }, label: en.cleanup.emptyTitle };
  }
  const bytes = selectedBytes(data, cleanup.selected);
  const value = bytes > 0 ? appSize(bytes) : en.common.dash;
  return {
    layout: "side",
    tone: bytes > 0 ? "ember" : "dark",
    segs: dirty.map((i) => itemSeg(i, cleanup.selected)),
    center: { kind: "count", value, unit: en.cleanup.selectedOf, long: true },
    label: label(value, en.cleanup.selectedOf),
  };
}

/** Plan 17: one segment per restore point, newest first; OSSI's own are ember. */
function restoreDial(restore: RestoreState): DialModel {
  const data = restore.data;
  if (!data) return QUIET;
  const r = en.restore;
  if (data.points.length === 0) {
    const off = data.protection === "off" || data.protection === "off_by_policy";
    const title = off ? (data.protection === "off" ? r.off.title(data.drive) : r.off.policy(data.drive)) : r.emptyTitle;
    return { layout: "center", tone: "dark", center: { kind: "message", title, meta: off ? undefined : r.emptyBody }, label: title };
  }
  const n = data.points.length;
  const newest = data.points[0];
  return {
    layout: "side",
    tone: data.protection === "on" ? "ember" : "dark",
    segs: data.points.map(pointSeg),
    center: { kind: "count", value: String(n), unit: r.unit(n) },
    label: label(String(n), r.unit(n), newest ? pointName(newest) : undefined),
  };
}

function pcDial(scan: ScanResult_Serialize | null, scanThisPc: () => void, canScan: boolean): DialModel {
  if (!scan) {
    if (canScan) {
      return { layout: "center", tone: "ember", full: "ember", center: { kind: "action", title: en.idle.cta, meta: en.idle.meta, run: scanThisPc }, label: en.idle.cta };
    }
    return { layout: "center", tone: "dark", center: { kind: "message", title: en.profile.notScanned, meta: en.profile.notScannedBody }, label: en.profile.notScanned };
  }
  const total = SCAN_STEPS.length;
  return {
    layout: "side",
    tone: "ember",
    segs: repeat("ember", total),
    center: { kind: "count", value: String(total), unit: en.scan.read(total) },
    label: label(String(total), en.scan.read(total)),
  };
}

/**
 * B54: the sign-in screen and Settings stand without the dial. It fades out
 * and only the glow behind the page keeps a colour: green once Central has answered.
 */
function offDial(tone: DialModel["tone"], label: string): DialModel {
  return { layout: "off", tone, center: { kind: "empty" }, label };
}

function accountDial(account: AccountStatus_Serialize): DialModel {
  switch (account.state) {
    case "guest":
      return offDial("ember", en.signin.title);
    case "signing_in":
      return offDial("quiet", en.account.signingIn);
    case "signed_in":
      return offDial("ok", `@${account.handle}`);
    case "unavailable":
      return offDial("dark", en.account.unavailable);
  }
}

function screenDial(screen: Screen, scanThisPc: () => void): DialModel {
  switch (screen.name) {
    case "booting":
      return { layout: "center", tone: "dark", center: { kind: "empty" }, label: en.app.name };
    case "blocked":
      return { layout: "alert", tone: "red", full: "red", center: { kind: "message", icon: "stop", title: en.blocked.cannotContinue }, label: en.blocked.cannotContinue };
    case "failed":
      return { layout: "alert", tone: "red", full: "red", center: { kind: "message", icon: "stop", title: en.errors.title }, label: en.errors.title };
    case "recovered":
      return { layout: "alert", tone: "ember", full: "ember", center: { kind: "message", icon: "mark", title: en.recovered.eyebrow }, label: en.recovered.eyebrow };
    case "idle":
      return { layout: "center", tone: "ember", full: "ember", center: { kind: "action", title: en.idle.cta, meta: en.idle.meta, run: scanThisPc }, label: en.idle.cta };
    case "scanning": {
      const total = screen.progress?.total ?? SCAN_STEPS.length;
      const done = screen.progress?.completed ?? 0;
      const segs = Array.from({ length: total }, (_, i): Seg => (i < done ? "ember" : i === done ? "hot" : "dim"));
      const unit = en.scan.read(total);
      return {
        layout: "side",
        tone: "ember",
        segs,
        center: { kind: "count", value: String(done), unit },
        label: label(String(done), unit),
        progress: { now: done, max: total, text: label(String(done), unit) },
      };
    }
    case "measuring": {
      if (screen.issue) {
        const failed = screen.issue.kind === "failed";
        const title =
          screen.issue.kind === "cancelled"
            ? en.measure.cancelledTitle
            : screen.issue.kind === "disturbed"
              ? en.measure.disturbedTitle
              : en.measure.failedTitle;
        return {
          layout: "alert",
          tone: failed ? "red" : "dark",
          full: failed ? "red" : undefined,
          center: { kind: "message", icon: failed ? "stop" : "mark", title },
          label: title,
        };
      }
      return countdownDial(en.measure.title, screen.progress, 30, 30);
    }
    case "plan_ready": {
      const plan = screen.view === "optimized" ? screen.plans.optimized : screen.plans.all_in;
      const outcome = planOutcome(plan, screen.view, screen.plans.all_in_adds_nothing, screen.plans.checklist.length);
      const settings = plan.summary.count;
      const unit = outcome.kind === "none_selected" ? en.plans.selectedSettings(settings) : en.plans.settings(settings);
      const dialLabel = outcome.empty
        ? label(planName(screen.view), outcome.ctaLabel)
        : label(planName(screen.view), String(settings), unit);
      return {
        layout: "side",
        tone: outcome.empty ? "dark" : "ember",
        segs: planSegs(plan),
        center: { kind: "count", value: String(settings), unit },
        label: dialLabel,
      };
    }
    case "applying":
      if (!screen.run) {
        return {
          layout: "side",
          tone: "ember",
          center: { kind: "count", value: "0", unit: en.applying.verified },
          label: en.applying.title(planName(screen.kind)),
          progress: { now: 0, max: 1, text: en.applying.starting },
        };
      }
      return runDial(screen.run, screen.statuses, true);
    case "waiting":
      return runDial(screen.run, undefined, false);
    case "after": {
      if (screen.issue) {
        return {
          layout: "alert",
          tone: "ember",
          full: "ember",
          center: { kind: "message", icon: "mark", title: en.after.failedTitle },
          label: en.after.failedTitle,
        };
      }
      const progress = screen.progress;
      const settling = progress === null || progress.step === "settling";
      const afterRestart = screen.run.confirmed_at !== null;
      const title = !settling ? en.after.title : afterRestart ? en.after.startupTitle : en.after.settlingTitle;
      return countdownDial(title, progress, afterRestart ? null : 10, settling ? (afterRestart ? 300 : 10) : 30);
    }
    case "report":
      return reportDial(screen.report);
  }
}

/**
 * What the dial shows right now (07b §10.2). One function, so the dial can stay
 * mounted while the screens around it change.
 */
export function dialOf(
  state: {
    screen: Screen;
    page: Page;
    history: HistoryState;
    autostart: AutostartState;
    cleanup: CleanupState;
    restore: RestoreState;
    lastScan: ScanResult_Serialize | null;
    account: AccountStatus_Serialize;
  },
  scanThisPc: () => void,
  scanCleanup: () => void,
): DialModel {
  if (state.page === "account") return accountDial(state.account);
  if (state.page === "history") return historyDial(state.history);
  if (state.page === "startup") return startupDial(state.autostart);
  if (state.page === "cleanup") return cleanupDial(state.cleanup, scanCleanup);
  if (state.page === "restore") return restoreDial(state.restore);
  if (state.page === "pc") {
    const canScan = state.screen.name === "idle" || state.screen.name === "plan_ready" || state.screen.name === "report";
    return pcDial(state.lastScan, scanThisPc, canScan);
  }
  if (state.page === "settings") return offDial("dark", en.settings.title);
  return screenDial(state.screen, scanThisPc);
}
