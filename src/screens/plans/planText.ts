import type { Cost, Finding_Serialize, PlanItem_Serialize, PlanKind, Plan_Serialize, Reboot, Plans_Serialize, ScanResult_Serialize, SkipReason } from "../../shared/bindings";
import { known } from "../../shared/format";
import { en } from "../../shared/i18n/en";
import type { Fact } from "../../shared/ui/parts";

export type PlanOutcomeKind =
  | "ready"
  | "none_selected"
  | "unknown"
  | "not_applicable"
  | "already_set"
  | "adds_nothing";

export interface PlanSkipCounts {
  alreadySet: number;
  notApplicable: number;
  unknown: number;
  blocked: number;
  requiresMissing: number;
  replaced: number;
  offered: number;
  selectedChanges: number;
  manualChecks: number;
}

export interface PlanOutcome {
  kind: PlanOutcomeKind;
  empty: boolean;
  ctaLabel: string;
  summaryLine: string;
  counts: PlanSkipCounts;
  facts: Fact[];
  breakdown: string[];
}

export function planOf(plans: Plans_Serialize, kind: PlanKind): Plan_Serialize {
  return plans[kind];
}

/** The plan only repeats the milder one before it. */
export function addsNothing(plans: Plans_Serialize, kind: PlanKind): boolean {
  return kind === "all_in" ? plans.all_in_adds_nothing : kind === "extreme" && plans.extreme_adds_nothing;
}

export function skipCounts(plan: Plan_Serialize, manualChecks: number): PlanSkipCounts {
  let alreadySet = 0;
  let notApplicable = 0;
  let unknown = 0;
  let blocked = 0;
  let requiresMissing = 0;
  let replaced = 0;
  for (const s of plan.skipped) {
    if (s.reason === "already_set") alreadySet += 1;
    else if (s.reason === "not_applicable") notApplicable += 1;
    else if ("unknown" in s.reason) unknown += 1;
    else if ("blocked" in s.reason) blocked += 1;
    else if ("requires_missing" in s.reason) requiresMissing += 1;
    else if ("replaced" in s.reason) replaced += 1;
  }
  return {
    alreadySet,
    notApplicable,
    unknown,
    blocked,
    requiresMissing,
    replaced,
    offered: plan.items.length,
    selectedChanges: plan.summary.count,
    manualChecks,
  };
}

/**
 * Derives the exact user-facing plan state from the engine's plan and skipped
 * reasons. Priority for zero changes:
 * 1. Offered changes exist, all unchecked -> "No changes selected" (unknown still reported)
 * 2. Any setting could not be read -> "Some settings couldn't be checked" (never green)
 * 3. Only non-applicable / blocked / replaced -> "No applicable changes"
 * 4. All applicable settings already match -> "No recommended changes"
 */
const SAY: Record<PlanKind, { cta: string; summary: string }> = {
  optimized: { cta: en.plans.applyOptimized, summary: en.plans.optimizedSay },
  all_in: { cta: en.plans.reviewAllIn, summary: en.plans.allInSay },
  extreme: { cta: en.plans.reviewExtreme, summary: en.plans.extremeSay },
};

export function planOutcome(plans: Plans_Serialize, planKind: PlanKind): PlanOutcome {
  const plan = planOf(plans, planKind);
  const manualChecks = plans.checklist.length;
  const counts = skipCounts(plan, manualChecks);
  const breakdown: string[] = [];
  if (counts.alreadySet > 0) breakdown.push(en.plans.alreadyRightCount(counts.alreadySet));
  if (counts.notApplicable > 0) breakdown.push(en.plans.notOnPcCount(counts.notApplicable));
  if (counts.unknown > 0) breakdown.push(en.plans.couldNotReadCount(counts.unknown));
  if (counts.blocked > 0) breakdown.push(en.plans.blockedCount(counts.blocked));
  if (counts.requiresMissing > 0) breakdown.push(en.plans.requiresMissingCount(counts.requiresMissing));
  if (counts.replaced > 0) breakdown.push(en.plans.replacedCount(counts.replaced));

  const zeroFacts = (): Fact[] => {
    const out: Fact[] = [];
    if (counts.unknown > 0) out.push({ text: en.plans.couldNotReadCount(counts.unknown), color: "ember" });
    if (counts.alreadySet > 0) out.push({ text: en.plans.alreadyRightCount(counts.alreadySet) });
    if (counts.notApplicable > 0) out.push({ text: en.plans.notOnPcCount(counts.notApplicable) });
    if (counts.blocked > 0) out.push({ text: en.plans.blockedCount(counts.blocked) });
    if (counts.manualChecks > 0) out.push({ text: en.plans.manualChecksCount(counts.manualChecks) });
    return out;
  };

  if (counts.selectedChanges === 0) {
    if (counts.offered > 0) {
      return {
        kind: "none_selected",
        empty: true,
        ctaLabel: en.plans.noChangesSelected,
        summaryLine: en.plans.noChangesSelectedBody,
        counts,
        facts: zeroFacts(),
        breakdown,
      };
    }
    if (counts.unknown > 0) {
      return {
        kind: "unknown",
        empty: true,
        ctaLabel: en.plans.someCouldNotBeChecked,
        summaryLine: en.plans.someCouldNotBeCheckedBody,
        counts,
        facts: zeroFacts(),
        breakdown,
      };
    }
    if (counts.alreadySet === 0) {
      return {
        kind: "not_applicable",
        empty: true,
        ctaLabel: en.plans.noApplicableChanges,
        summaryLine: en.plans.noApplicableChangesBody,
        counts,
        facts: zeroFacts(),
        breakdown,
      };
    }
    return {
      kind: "already_set",
      empty: true,
      ctaLabel: en.plans.noRecommendedChanges,
      summaryLine: en.plans.noRecommendedChangesBody,
      counts,
      facts: zeroFacts(),
      breakdown,
    };
  }

  if (addsNothing(plans, planKind)) {
    return {
      kind: "adds_nothing",
      empty: true,
      ctaLabel: en.plans.allInAddsNothingShort,
      summaryLine: planKind === "extreme" ? en.plans.extremeAddsNothing : en.plans.allInAddsNothing,
      counts,
      facts: planFacts(plan, counts.alreadySet),
      breakdown,
    };
  }

  return {
    kind: "ready",
    empty: false,
    ctaLabel: SAY[planKind].cta,
    summaryLine: SAY[planKind].summary,
    counts,
    facts: planFacts(plan, counts.alreadySet),
    breakdown,
  };
}

/** Selected settings (one per tweak). */
export function settingCount(items: PlanItem_Serialize[]): number {
  return items.filter((i) => i.selected).length;
}

/** Selected concrete targets (startup apps or multi-op entries counted one by one). */
export function changeCount(items: PlanItem_Serialize[]): number {
  return items.filter((i) => i.selected).reduce((n, i) => n + Math.max(1, i.changes.filter((c) => c.selected).length), 0);
}

export function isBlockedByTamper(reason: SkipReason): boolean {
  return typeof reason === "object" && "blocked" in reason && reason.blocked === "tamper_protection";
}

export function finishNote(plan: Plan_Serialize): string | null {
  if (plan.summary.reboot === "required") return en.plans.restartToFinish;
  if (plan.summary.reboot === "sign_out") return en.plans.signOutToFinish;
  return null;
}

const COST_ORDER: Cost[] = ["irreversible", "security", "feature", "stability", "latency", "power"];

/** Costs that are marked red wherever they are shown (07b §10.1). */
export function isRedCost(costs: Cost[]): boolean {
  return costs.includes("irreversible") || costs.includes("security");
}

/** The one cost in words beside a change (07 §1.1), the strongest first, and when it takes effect. */
export function costTag(costs: Cost[], reboot: Reboot): string {
  const cost = COST_ORDER.find((c) => costs.includes(c));
  const when = reboot === "required" ? en.costs.restart : reboot === "sign_out" ? en.costs.signOut : null;
  return [cost ? en.costs[cost] : null, when].filter(Boolean).join(" · ");
}

/** Facts under the dial: affected targets (if different), how it finishes, undoability, strongest cost, and how many settings already match. */
export function planFacts(plan: Plan_Serialize, alreadySet = 0): Fact[] {
  const selected = plan.items.filter((i) => i.selected);
  if (selected.length === 0) return [];
  const has = (cost: Cost) => selected.some((i) => i.costs.includes(cost));
  const irreversible = selected.filter((i) => i.costs.includes("irreversible")).length;
  const reboot = plan.summary.reboot;
  const cost: Fact | null = has("security")
    ? { text: en.plans.lowersSecurity, color: "red" }
    : has("feature")
      ? { text: en.plans.costsFeatures, color: "ember" }
      : has("power")
        ? { text: en.plans.usesMorePower, color: "ember" }
        : has("stability")
          ? { text: en.costs.stability, color: "ember" }
          : has("latency")
            ? { text: en.costs.latency, color: "ember" }
            : null;
  const targets = plan.summary.changes !== plan.summary.count ? [{ text: en.plans.targetsCount(plan.summary.changes) }] : [];
  return [
    ...targets,
    { text: reboot === "required" ? en.plans.restartOnce : reboot === "sign_out" ? en.plans.signOutOnce : en.plans.noRestart },
    irreversible > 0 ? { text: en.plans.cannotUndoCount(irreversible), color: "red" } : { text: en.plans.allUndoable },
    ...(cost ? [cost] : []),
    ...(alreadySet > 0 ? [{ text: en.plans.alreadyRightCount(alreadySet) }] : []),
  ];
}

export function findingText(finding: Finding_Serialize, scan: ScanResult_Serialize): string {
  const displayName = (index: number, name?: string | null) => {
    const displays = known(scan.profile.displays) ?? [];
    const display = displays[index];
    return name ?? (display ? known(display.name) : undefined) ?? en.checklist.unnamedDisplay;
  };
  switch (finding.finding) {
    case "refresh_below_max":
      return en.checklist.refreshBelowMax(displayName(finding.display, finding.name), finding.current_hz, finding.max_hz);
    case "display_on_integrated_gpu":
      return en.checklist.displayOnIntegratedGpu(displayName(finding.display, finding.name));
    case "system_disk_is_hdd":
      return en.checklist.systemDiskIsHdd;
    case "single_memory_module":
      return en.checklist.singleMemoryModule;
    case "memory_below_rated":
      return en.checklist.memoryBelowRated(finding.configured_mts, finding.rated_mts);
    case "dynamic_refresh_rate_on":
      return en.checklist.dynamicRefreshRateOn(displayName(finding.display, finding.name));
  }
}

/** The heading a skipped tweak is listed under in "Not included" (04 §2). */
export function skipHeading(reason: SkipReason): string {
  if (reason === "already_set") return en.inspect.alreadySet;
  if (reason === "not_applicable") return en.inspect.notApplicable;
  if ("unknown" in reason) return en.inspect.unknown;
  if ("replaced" in reason) return en.inspect.replaced;
  if ("requires_missing" in reason) return en.inspect.requiresMissing;
  return en.inspect.blocked;
}
