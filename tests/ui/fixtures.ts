import type {
  AutostartEntry_Serialize,
  AutostartList_Serialize,
  Comparison_Serialize,
  Cost,
  Finding_Serialize,
  Group,
  MeasureStatus,
  Measurement_Serialize,
  OsInfo,
  Phase,
  PlanItem_Serialize,
  RestorePointList_Serialize,
  WindowsPoint_Serialize,
  PlanKind,
  Plan_Serialize,
  Plans_Serialize,
  Probe,
  Reboot,
  RunReport_Serialize,
  RunSummary_Serialize,
  Run_Serialize,
  ScanResult_Serialize,
  Skipped,
  TweakInfo,
  UndoReport_Serialize,
  CleanupScan_Serialize,
} from "../../src/shared/bindings";

export const SCAN_ID = "scan-anon-0001";
export const RUN_ID = "0194000000000001";
export const CATALOG_VERSION = 1;

const known = <T,>(value: T): Probe<T> => ({ known: value });

export const OS_INFO: OsInfo = {
  build: 26100,
  ubr: known(2605),
  display_version: known("24H2"),
  edition_id: known("Professional"),
  edition: known("pro"),
  product_type: "workstation",
  arch: "x64",
};

export const ANON_SCAN: ScanResult_Serialize = {
  scan_id: SCAN_ID,
  catalog_version: CATALOG_VERSION,
  duration_ms: 1420,
  profile: {
    schema: 1,
    scanned_at: "2026-01-15T10:00:00Z",
    duration_ms: 1420,
    os: OS_INFO,
    cpu: {
      vendor: "amd",
      brand: known("Test Desktop 8-Core CPU"),
      physical_cores: known(8),
      logical_processors: known(16),
      hybrid: known(false),
      l3_cache_bytes: known([33_554_432]),
    },
    gpus: known([
      {
        vendor: "nvidia",
        name: known("Test Discrete GPU 12 GB"),
        kind: known("discrete"),
        dedicated_memory_bytes: known(12_884_901_888),
        driver_version: known("566.14"),
        driver_date: known("2025-11-12"),
        hags_supported: known(true),
      },
    ]),
    displays: known([
      {
        name: known("Primary Display"),
        internal: false,
        primary: known(true),
        mode: known({ width: 2560, height: 1440, refresh_hz: 120 }),
        max_refresh_hz: known(144),
        dynamic_refresh_rate: known(false),
        gpu: 0,
      },
    ]),
    memory: {
      total_bytes: known(34_359_738_368),
      modules: known([
        {
          size_bytes: 17_179_869_184,
          kind: known("ddr5"),
          form_factor: known("dimm"),
          speed_mts: known(6000),
          configured_speed_mts: known(6000),
        },
        {
          size_bytes: 17_179_869_184,
          kind: known("ddr5"),
          form_factor: known("dimm"),
          speed_mts: known(6000),
          configured_speed_mts: known(6000),
        },
      ]),
    },
    storage: {
      disks: known([
        {
          model: known("Test NVMe SSD 1 TB"),
          media: known("ssd"),
          bus: known("nvme"),
          size_bytes: known(1_000_204_886_016),
          is_system: known(true),
        },
      ]),
      system_drive_free_bytes: known(420_000_000_000),
      system_drive_total_bytes: known(1_000_000_000_000),
    },
    network: known([]),
    power: {
      source: known("ac"),
      has_battery: known(false),
      active_scheme: known({
        guid: "381b4222-f694-41f0-9685-ff5bb260df2e",
        name: known("Balanced"),
        personality: known("balanced"),
      }),
      schemes: known([
        {
          guid: "381b4222-f694-41f0-9685-ff5bb260df2e",
          name: known("Balanced"),
          personality: known("balanced"),
        },
      ]),
      modern_standby: known(false),
      platform_role: known("desktop"),
    },
    chassis: known("desktop"),
    security: {
      tamper_protection: known(true),
      realtime_protection: known(true),
      defender_mode: known("Normal"),
      antivirus: known([]),
      vbs: known("off"),
      memory_integrity_running: known(false),
      uac: {
        enabled: known(true),
        admin_prompt: known(5),
        secure_desktop: known(true),
      },
      system_drive_encryption: known({
        protection: "off",
        conversion: "fully_decrypted",
        hardware: known(false),
      }),
      secure_boot: known("on"),
    },
    environment: {
      virtual_machine: known(false),
      domain_joined: known(false),
      entra_joined: known(false),
      mdm_enrolled: known(false),
      reboot_pending: known([]),
      elevated: true,
      process_is_interactive_user: known(true),
    },
    apps: {
      edge_installed: known(true),
      packages: known([]),
    },
  },
  states: [],
};

function regItem(
  tweak: string,
  group: Group,
  costs: Cost[],
  reboot: Reboot = "none",
  key = "Software\\Test\\Optimizer",
  name = tweak,
): PlanItem_Serialize {
  return {
    tweak,
    group,
    selected: true,
    optional: false,
    replaced_by: null,
    costs,
    reboot,
    effect: "documented",
    evidence: "A",
    candidate: false,
    changes: [
      {
        target: { type: "registry", hive: "machine", key, name },
        current: { kind: "dword", value: 0 },
        desired: { kind: "dword", value: 1 },
        id: null,
        selected: true,
      },
    ],
  };
}

export const FOUR_OFFERED_ITEMS: PlanItem_Serialize[] = [
  regItem("gaming.game-mode.on", "performance", []),
  regItem("gaming.hags.on", "performance", [], "required"),
  regItem("power.plan.performance", "performance", ["power"]),
  regItem("background.edge.background-mode.off", "performance", []),
];

export const STARTUP_ITEM: PlanItem_Serialize = {
  tweak: "background.startup-apps",
  group: "comfort",
  selected: true,
  optional: false,
  replaced_by: null,
  costs: ["feature"],
  reboot: "sign_out",
  effect: "measured",
  evidence: "A",
  candidate: false,
  changes: [
    {
      target: { type: "startup_entry", id: "run-user:ChatApp", name: "ChatApp", location: "run_user", publisher: "Test Corp" },
      current: { kind: "bool", value: true },
      desired: { kind: "bool", value: false },
      id: "background.startup-apps/ChatApp",
      selected: true,
    },
    {
      target: { type: "startup_entry", id: "run-user:MusicApp", name: "MusicApp", location: "run_user", publisher: "Audio Ltd" },
      current: { kind: "bool", value: true },
      desired: { kind: "bool", value: false },
      id: "background.startup-apps/MusicApp",
      selected: true,
    },
  ],
};

export const MIXED_8_PLUS_1_SKIPPED: Skipped[] = [
  { tweak: "gaming.game-mode.on", reason: "already_set" },
  { tweak: "gaming.hags.on", reason: "already_set" },
  { tweak: "gaming.fullscreen-optimizations.on", reason: "already_set" },
  { tweak: "power.plan.performance", reason: "already_set" },
  { tweak: "background.edge.background-mode.off", reason: "already_set" },
  { tweak: "background.edge.startup-boost.off", reason: "already_set" },
  { tweak: "storage.ntfs-last-access.off", reason: "already_set" },
  { tweak: "network.eee.off", reason: "already_set" },
  { tweak: "power.mode.best-performance", reason: "not_applicable" },
];

export const ONLY_MATCHED_SKIPPED: Skipped[] = MIXED_8_PLUS_1_SKIPPED.filter((s) => s.reason === "already_set");

export const ONLY_NOT_APPLICABLE_SKIPPED: Skipped[] = [
  { tweak: "power.mode.best-performance", reason: "not_applicable" },
  { tweak: "network.eee.off", reason: "not_applicable" },
  { tweak: "network.interrupt-moderation.off", reason: "not_applicable" },
];

export const UNKNOWN_SKIPPED: Skipped[] = [
  { tweak: "gaming.game-mode.on", reason: "already_set" },
  { tweak: "gaming.hags.on", reason: { unknown: { failed: "access denied reading GPU key" } } },
  { tweak: "power.plan.performance", reason: { unknown: "needs_elevation" } },
];

export const SAMPLE_CHECKLIST: Finding_Serialize[] = [
  { finding: "refresh_below_max", display: 0, name: "Primary Display", current_hz: 120, max_hz: 144 },
];

/** The operation types and the group added in the 2026-12-13 catalogue review. */
export const REVIEW_ITEMS: PlanItem_Serialize[] = [
  {
    ...regItem("display.refresh-rate.max", "performance", ["power"]),
    changes: [
      {
        target: { type: "display", device: "DISPLAY2", monitor: known("Test Monitor") },
        current: { kind: "bool", value: false },
        desired: { kind: "bool", value: true },
        id: null,
        selected: true,
      },
    ],
  },
  regItem("privacy.advertising-id.off", "privacy", []),
];

export const SEARCH_INDEXING_ITEM: PlanItem_Serialize = {
  ...regItem("background.search-indexing.off", "performance", ["feature"]),
  effect: "measured",
  evidence: "B",
  changes: [
    {
      target: { type: "service", name: "WSearch" },
      current: { kind: "text", value: "auto" },
      desired: { kind: "text", value: "disabled" },
      id: null,
      selected: true,
    },
  ],
};

function overclockItem(level: "mild" | "hard", core: number, memory: number): PlanItem_Serialize {
  const change = (domain: "core" | "memory", mhz: number) => ({
    target: { type: "gpu_clock" as const, uuid: "GPU-test", name: { known: "NVIDIA GeForce RTX 4070" }, domain },
    current: { kind: "megahertz" as const, value: 0 },
    desired: { kind: "megahertz" as const, value: mhz },
    id: null,
    selected: true,
  });
  return {
    ...regItem(`gaming.gpu-overclock.${level}`, "performance", ["stability", "power"]),
    evidence: "B",
    optional: level === "hard",
    changes: [change("core", core), change("memory", memory)],
  };
}

function driverItem(tweak: string, cost: Cost, setting: "smooth_motion" | "resizable_bar", before: number, after: number): PlanItem_Serialize {
  return {
    ...regItem(tweak, "performance", [cost]),
    evidence: "B",
    optional: true,
    changes: [
      { target: { type: "nvidia_profile", setting }, current: { kind: "dword", value: before }, desired: { kind: "dword", value: after }, id: null, selected: true },
    ],
  };
}

const HARD = "gaming.gpu-overclock.hard";

export const EXTREME_ITEMS: PlanItem_Serialize[] = [
  overclockItem("hard", 175, 2000),
  overclockItem("mild", 100, 1000),
  driverItem("gaming.nvidia-resizable-bar.all-games", "stability", "resizable_bar", 1, 2),
  driverItem("gaming.nvidia-smooth-motion.on", "latency", "smooth_motion", 0, 1),
];

export const OPTIONAL_IDS = new Set(EXTREME_ITEMS.filter((i) => i.optional).map((i) => i.tweak));

export const CATALOG_INFO: TweakInfo[] = [
  ...[...FOUR_OFFERED_ITEMS, ...REVIEW_ITEMS, SEARCH_INDEXING_ITEM, ...EXTREME_ITEMS].map((item) => ({
    id: item.tweak,
    group: item.group,
    costs: item.costs,
    evidence: item.evidence,
    effect: item.effect,
    reboot: item.reboot,
    requires: [],
    sources: ["https://learn.microsoft.com/en-us/windows/"],
    retired: false,
  })),
  {
    id: STARTUP_ITEM.tweak,
    group: STARTUP_ITEM.group,
    costs: STARTUP_ITEM.costs,
    evidence: STARTUP_ITEM.evidence,
    effect: STARTUP_ITEM.effect,
    reboot: STARTUP_ITEM.reboot,
    requires: [],
    sources: ["https://learn.microsoft.com/en-us/windows/"],
    retired: false,
  },
];

export type ScenarioId =
  | "four-offered"
  | "four-deselected"
  | "mixed-8-plus-1"
  | "only-matched"
  | "only-not-applicable"
  | "unknown-settings"
  | "catalog-review";

function rebootRank(reboot: Reboot): number {
  return reboot === "required" ? 2 : reboot === "sign_out" ? 1 : 0;
}

/** Computes a deterministic revision string matching the engine's contract. */
export function computeRevision(scanId: string, catalogVersion: number, plan: Plan_Serialize): string {
  const payload = JSON.stringify({
    scanId,
    catalogVersion,
    kind: plan.kind,
    items: plan.items
      .filter((i) => i.selected)
      .map((i) => ({
        tweak: i.tweak,
        costs: i.costs,
        reboot: i.reboot,
        changes: i.changes
          .filter((c) => c.selected)
          .map((c) => ({ id: c.id, target: c.target, desired: c.desired })),
      })),
  });
  let hash = 0x811c9dc5;
  for (let i = 0; i < payload.length; i++) {
    hash ^= payload.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return `rev-${(hash >>> 0).toString(16).padStart(8, "0")}-${plan.kind}-${plan.summary.changes}`;
}

export function buildPlanWithExclusions(
  kind: PlanKind,
  rawItems: PlanItem_Serialize[],
  skipped: Skipped[],
  excluded: Set<string>,
): Plan_Serialize {
  const hardOn = excluded.has(`+${HARD}`) && rawItems.some((i) => i.tweak === HARD);
  const items = rawItems.map((item) => {
    const replaced_by = hardOn && item.tweak === "gaming.gpu-overclock.mild" ? HARD : null;
    if (item.optional || replaced_by) return { ...item, replaced_by, selected: excluded.has(`+${item.tweak}`) && !replaced_by };
    const changes = item.changes.map((c) => ({
      ...c,
      selected: c.id ? !excluded.has(c.id) : !excluded.has(item.tweak),
    }));
    const hasSubIds = changes.some((c) => c.id !== null);
    const selected = hasSubIds ? changes.some((c) => c.id !== null && c.selected) : !excluded.has(item.tweak);
    return { ...item, selected, changes };
  });

  const per_cost: Partial<Record<Cost, number>> = {};
  const irreversible: string[] = [];
  let count = 0;
  let changes = 0;
  let reboot: Reboot = "none";

  for (const item of items) {
    if (!item.selected) continue;
    count += 1;
    changes += item.changes.filter((c) => c.selected).length;
    for (const cost of item.costs) per_cost[cost] = (per_cost[cost] ?? 0) + 1;
    if (rebootRank(item.reboot) > rebootRank(reboot)) reboot = item.reboot;
    if (item.costs.includes("irreversible")) irreversible.push(item.tweak);
  }

  const plan: Plan_Serialize = {
    kind,
    revision: "",
    items,
    skipped,
    summary: { count, changes, per_cost, reboot, irreversible },
  };
  plan.revision = computeRevision(SCAN_ID, CATALOG_VERSION, plan);
  return plan;
}

export function buildScenarioPlans(scenario: ScenarioId, excluded: Set<string>): Plans_Serialize {
  let optimizedItems: PlanItem_Serialize[] = [];
  let optimizedSkipped: Skipped[] = [];
  let allInExtra: PlanItem_Serialize[] = [];
  let checklist: Finding_Serialize[] = [];

  switch (scenario) {
    case "four-offered":
    case "four-deselected":
      optimizedItems = FOUR_OFFERED_ITEMS;
      optimizedSkipped = [];
      allInExtra = [STARTUP_ITEM];
      break;
    case "mixed-8-plus-1":
      optimizedItems = [];
      optimizedSkipped = MIXED_8_PLUS_1_SKIPPED;
      allInExtra = [STARTUP_ITEM];
      checklist = SAMPLE_CHECKLIST;
      break;
    case "only-matched":
      optimizedItems = [];
      optimizedSkipped = ONLY_MATCHED_SKIPPED;
      allInExtra = [];
      break;
    case "only-not-applicable":
      optimizedItems = [];
      optimizedSkipped = ONLY_NOT_APPLICABLE_SKIPPED;
      allInExtra = [];
      break;
    case "unknown-settings":
      optimizedItems = [];
      optimizedSkipped = UNKNOWN_SKIPPED;
      allInExtra = [];
      break;
    case "catalog-review":
      optimizedItems = REVIEW_ITEMS;
      optimizedSkipped = [];
      allInExtra = [SEARCH_INDEXING_ITEM];
      break;
  }

  const optimized = buildPlanWithExclusions("optimized", optimizedItems, optimizedSkipped, excluded);
  const all_in = buildPlanWithExclusions("all_in", [...optimizedItems, ...allInExtra], optimizedSkipped, excluded);
  const extremeExtra = scenario === "catalog-review" || scenario === "four-offered" ? EXTREME_ITEMS : [];
  const extreme = buildPlanWithExclusions("extreme", [...optimizedItems, ...allInExtra, ...extremeExtra], optimizedSkipped, excluded);
  const optIds = new Set(optimized.items.map((i) => i.tweak));
  const allIds = new Set(all_in.items.map((i) => i.tweak));
  const all_in_adds_nothing = optIds.size === allIds.size && [...optIds].every((id) => allIds.has(id));

  return {
    scan_id: SCAN_ID,
    catalog_version: CATALOG_VERSION,
    optimized,
    all_in,
    all_in_adds_nothing,
    extreme,
    extreme_adds_nothing: extremeExtra.length === 0,
    checklist,
  };
}

export function buildMeasurement(phase: Phase, status: MeasureStatus = "ok"): Measurement_Serialize {
  const discarded = status === "disturbed" ? 22 : 0;
  return {
    phase,
    started_at: phase === "before" ? "2026-01-15T10:00:30Z" : "2026-01-15T10:01:30Z",
    conditions: {
      power_source: known("ac"),
      uptime_s: known(900),
      samples_total: 30,
      samples_discarded: discarded,
    },
    status,
    metrics: [
      { id: "cpu_idle", value: known({ median: phase === "before" ? 2.4 : 2.1, p25: 1.9, p75: 2.7 }) },
      { id: "mem_used", value: known({ median: phase === "before" ? 5400 : 5100, p25: 5050, p75: 5450 }) },
    ],
    boot: { unknown: "skipped" },
  };
}

export function buildAppliedRun(
  kind: PlanKind,
  plan: Plan_Serialize,
  before: Measurement_Serialize | null = null,
  scanId: string = SCAN_ID,
): Run_Serialize {
  const selected = plan.items.filter((i) => i.selected);
  return {
    id: RUN_ID,
    schema: 1,
    plan: kind,
    scan_id: scanId,
    catalog_version: CATALOG_VERSION,
    started_at: "2026-01-15T10:01:00Z",
    finished_at: "2026-01-15T10:01:02Z",
    state: "completed",
    restore_point: {
      outcome: "created",
      sequence: 1,
      created_at: "2026-01-15T10:01:00Z",
      code: null,
      duration_ms: 410,
    },
    items: selected.map((item) => ({
      tweak: item.tweak,
      phase: 1,
      status: "applied",
      snapshot:
        item.changes.filter((c) => c.selected).length > 1
          ? {
              taken_at: "2026-01-15T10:01:00Z",
              ops: item.changes
                .filter((c) => c.selected)
                .map((c, idx) => ({
                  op: idx,
                  kind: c.target.type,
                  target: c.target,
                  before: c.current,
                  written: c.desired,
                  created: [],
                })),
            }
          : null,
      error: null,
    })),
    measurements: { before, after: null },
    undo: [],
    confirmed_at: null,
    reopen: null,
  };
}

export function buildReport(run: Run_Serialize): RunReport_Serialize {
  const comparisons: Comparison_Serialize[] | null =
    run.measurements.before && run.measurements.after
      ? [
          {
            id: "cpu_idle",
            before: known(2.4),
            after: known(2.1),
            change: -0.3,
            verdict: "no_difference",
            note: null,
          },
          {
            id: "mem_used",
            before: known(5400),
            after: known(5100),
            change: -300,
            verdict: "better",
            note: null,
          },
          {
            id: "processes",
            before: known(160),
            after: known(130),
            change: -30,
            verdict: "observed",
            note: null,
          },
          {
            id: "services",
            before: known(90),
            after: known(96),
            change: 6,
            verdict: "observed",
            note: null,
          },
        ]
      : null;
  const undoneTweaks = new Set(
    run.undo
      .filter((u) => u.status === "restored" || u.status === "restored_pending_reboot")
      .map((u) => u.tweak),
  );
  return {
    run,
    comparisons,
    owned: {
      undoable: run.items.filter((i) => i.status === "applied" && !undoneTweaks.has(i.tweak)).map((i) => i.tweak),
      irreversible: [],
    },
  };
}

export function buildWaitingRun(): Run_Serialize {
  return {
    id: "0194000000000002",
    schema: 1,
    plan: "optimized",
    scan_id: SCAN_ID,
    catalog_version: CATALOG_VERSION,
    started_at: "2026-01-15T10:01:00Z",
    finished_at: null,
    state: "pending_reboot",
    restore_point: {
      outcome: "created",
      sequence: 1,
      created_at: "2026-01-15T10:01:00Z",
      code: null,
      duration_ms: 410,
    },
    items: [
      { tweak: "gaming.game-mode.on", phase: 1, status: "applied", snapshot: null, error: null },
      { tweak: "power.plan.performance", phase: 1, status: "applied", snapshot: null, error: null },
      { tweak: "gaming.hags.on", phase: 1, status: "pending_reboot", snapshot: null, error: null },
    ],
    measurements: { before: null, after: null },
    undo: [],
    confirmed_at: null,
    reopen: { state: "scheduled", at: "2026-01-15T10:01:02Z", expires_at: "2026-01-22T10:01:02Z", detail: null },
  };
}

export function buildIssueHistoryReport(): RunReport_Serialize {
  const run: Run_Serialize = {
    id: "0194000000000003",
    schema: 1,
    plan: "all_in",
    scan_id: SCAN_ID,
    catalog_version: CATALOG_VERSION,
    started_at: "2026-01-15T10:01:00Z",
    finished_at: "2026-01-15T10:01:04Z",
    state: "completed",
    restore_point: {
      outcome: "disabled",
      sequence: null,
      created_at: null,
      code: null,
      duration_ms: 25,
    },
    items: [
      { tweak: "gaming.game-mode.on", phase: 1, status: "applied", snapshot: null, error: null },
      { tweak: "gaming.hags.on", phase: 1, status: "applied", snapshot: null, error: null },
      { tweak: "power.plan.performance", phase: 1, status: "applied", snapshot: null, error: null },
      {
        tweak: "background.edge.background-mode.off",
        phase: 1,
        status: "failed_not_restored",
        snapshot: null,
        error: { op: 0, phase: "write", code: 5, reason: "access_denied", message: "access denied on registry key" },
      },
    ],
    measurements: {
      before: buildMeasurement("before", "disturbed"),
      after: buildMeasurement("after", "ok"),
    },
    undo: [
      { at: "2026-01-16T09:00:00Z", tweak: "gaming.hags.on", status: "drifted", released: [], error: null, after_crash: false },
      { at: "2026-01-16T09:05:00Z", tweak: "power.plan.performance", status: "restored", released: [0], error: null, after_crash: false },
    ],
    confirmed_at: "2026-01-15T10:01:04Z",
    reopen: null,
  };
  return {
    run,
    comparisons: [
      {
        id: "cpu_idle",
        before: known(2.4),
        after: known(2.1),
        change: null,
        verdict: "unavailable",
        note: "disturbed",
      },
      {
        id: "mem_used",
        before: known(5400),
        after: known(5100),
        change: null,
        verdict: "unavailable",
        note: "disturbed",
      },
    ],
    owned: {
      undoable: ["gaming.game-mode.on", "gaming.hags.on"],
      irreversible: [],
    },
  };
}

export function buildSingleUndoResult(runId: string, tweak: string): UndoReport_Serialize {
  return {
    items: [{ run: runId, tweak, status: "restored", error: null }],
    reboot: "none",
  };
}

export function buildRunSummary(run: Run_Serialize): RunSummary_Serialize {
  return {
    id: run.id,
    plan: run.plan,
    started_at: run.started_at,
    state: run.state,
    applied: run.items.filter((i) => i.status === "applied").length,
    pending: run.items.filter((i) => i.status === "pending_reboot" || i.status === "pending_sign_out" || i.status === "in_progress").length,
    failed: run.items.filter((i) => i.status === "failed" || i.status === "failed_not_restored").length,
    skipped: 0,
    reverted: run.items.filter((i) => i.status === "reverted").length,
    not_effective: run.items.filter((i) => i.status === "not_effective").length,
    undone: run.undo.filter((u) => u.status === "restored" || u.status === "restored_pending_reboot").length,
    restore_point: run.restore_point?.outcome ?? null,
  };
}

/** Plan 15: anonymous startup apps covering every kind of row. */
export function buildAutostartList(mode: string): AutostartList_Serialize {
  const entry = (over: Partial<AutostartEntry_Serialize> & Pick<AutostartEntry_Serialize, "id" | "name">): AutostartEntry_Serialize => ({
    publisher: "Example Corp",
    source: "run_user",
    program: "C:\Program Files\Example\app.exe",
    icon: null,
    enabled: true,
    by_policy: false,
    all_in: { kind: "turns_off" },
    at_sign_in: null,
    now: null,
    ...over,
  });
  const entries: AutostartEntry_Serialize[] = [
    entry({ id: "run-user:Chat", name: "Chat App", at_sign_in: { cpu_ms: 4200, disk_bytes: 90 * 2 ** 20, level: "high", sign_ins: 3 }, now: { processes: 4, memory_bytes: 310 * 2 ** 20 } }),
    entry({ id: "run-machine:Tray", name: "Device Tray", all_in: { kind: "keeps", reason: "driver" }, at_sign_in: { cpu_ms: 420, disk_bytes: 200 * 1024, level: "medium", sign_ins: 3 } }),
    entry({ id: "run-user:Music", name: "Music Player", enabled: false, at_sign_in: { cpu_ms: 120, disk_bytes: 100 * 1024, level: "low", sign_ins: 2 } }),
    entry({ id: "package:Example.Notes_abc:NotesStartup", name: "Notes", source: "packaged", all_in: { kind: "untouched" }, now: { processes: 1, memory_bytes: 12 * 2 ** 20 } }),
    entry({ id: "package:Example.Managed_abc:Managed", name: "Managed Agent", source: "packaged", all_in: { kind: "untouched" }, by_policy: true }),
  ];
  const fresh = mode === "fresh";
  return {
    entries: mode === "empty" ? [] : entries,
    record: { sign_ins: fresh ? 5 : 1, newest: fresh ? "2026-12-13T08:00:00Z" : "2026-09-22T19:59:27Z", stale: !fresh, recorder: fresh ? "running" : "stopped", unavailable: null },
    live: true,
    packaged_unavailable: null,
    read_at: "2026-12-13T09:00:00Z",
  };
}

/** Plan 16: a system drive with something to clean in each kind of group. */
export function buildCleanupScan(mode: string): CleanupScan_Serialize {
  const item = (id: string, bytes: number | null, cost: CleanupScan_Serialize["items"][number]["cost"] = null, irreversible = false) => ({
    id,
    preselected: cost === null,
    cost,
    irreversible,
    bytes,
    unavailable: bytes === null ? ("not_recorded" as const) : null,
  });
  const items =
    mode === "empty"
      ? [item("temp.user", 0), item("cache.thumbnails", 0)]
      : [
          item("temp.user", 3_450_770_472),
          item("cache.internet", 386_378_848),
          item("cache.thumbnails", 28_574_040),
          item("logs.setup", 0),
          item("cache.shaders", 897_890_090, "shader_rebuild"),
          item("windows.previous", 12_000_000_000, "no_windows_rollback", true),
          item("update.reset-base", null, "updates_permanent", true),
        ];
  return {
    drive: { letter: "C:", free_bytes: 1_287_358_902_272, total_bytes: 1_999_233_871_872, action: "retrim" },
    items,
    read_at: "2026-12-14T10:00:00Z",
  };
}

/** Plan 17: an OSSI point from a run, a Windows Update point and a checkpoint. */
export function buildRestorePoints(mode: string): RestorePointList_Serialize {
  const points: WindowsPoint_Serialize[] = [
    { sequence: 42, name: "OSSI Optimizer · All in", kind: "settings", created_at: "2026-12-13T21:04:00Z", run: "0000000000000001", by_ossi: true },
    { sequence: 41, name: "Windows Update", kind: "update", created_at: "2026-12-10T03:12:00Z", run: null, by_ossi: false },
    { sequence: 40, name: "Scheduled Checkpoint", kind: "checkpoint", created_at: "2026-12-03T09:30:00Z", run: null, by_ossi: false },
  ];
  return {
    drive: "C:",
    protection: mode === "off" ? "off" : "on",
    space: mode === "off" ? null : { used_bytes: 3_221_225_472, max_bytes: 21_474_836_480 },
    points: mode === "empty" ? [] : points,
    read_at: "2026-12-14T10:00:00Z",
  };
}
