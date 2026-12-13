import type {
  Cost,
  Finding_Serialize,
  Group,
  OsInfo,
  PlanItem_Serialize,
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

export const CATALOG_INFO: TweakInfo[] = [
  ...FOUR_OFFERED_ITEMS.map((item) => ({
    id: item.tweak,
    group: item.group,
    costs: item.costs,
    evidence: item.evidence,
    effect: item.effect,
    reboot: item.reboot,
    requires: [],
    sources: ["https://learn.microsoft.com/en-us/windows/"],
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
  },
];

export type ScenarioId =
  | "four-offered"
  | "four-deselected"
  | "mixed-8-plus-1"
  | "only-matched"
  | "only-not-applicable"
  | "unknown-settings";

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
  const items = rawItems.map((item) => {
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
  }

  const optimized = buildPlanWithExclusions("optimized", optimizedItems, optimizedSkipped, excluded);
  const all_in = buildPlanWithExclusions("all_in", [...optimizedItems, ...allInExtra], optimizedSkipped, excluded);
  const optIds = new Set(optimized.items.map((i) => i.tweak));
  const allIds = new Set(all_in.items.map((i) => i.tweak));
  const all_in_adds_nothing = optIds.size === allIds.size && [...optIds].every((id) => allIds.has(id));

  return {
    scan_id: SCAN_ID,
    catalog_version: CATALOG_VERSION,
    optimized,
    all_in,
    all_in_adds_nothing,
    checklist,
  };
}

export function buildAppliedRun(kind: PlanKind, plan: Plan_Serialize): Run_Serialize {
  const selected = plan.items.filter((i) => i.selected);
  return {
    id: RUN_ID,
    schema: 1,
    plan: kind,
    scan_id: SCAN_ID,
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
      snapshot: null,
      error: null,
    })),
    measurements: { before: null, after: null },
    undo: [],
    confirmed_at: null,
    reopen: null,
  };
}

export function buildReport(run: Run_Serialize): RunReport_Serialize {
  return {
    run,
    comparisons: null,
    owned: {
      undoable: run.items.map((i) => i.tweak),
      irreversible: [],
    },
  };
}

export function buildRunSummary(run: Run_Serialize): RunSummary_Serialize {
  return {
    id: run.id,
    plan: run.plan,
    started_at: run.started_at,
    state: run.state,
    applied: run.items.filter((i) => i.status === "applied").length,
    pending: 0,
    failed: 0,
    skipped: 0,
    reverted: 0,
    not_effective: 0,
    undone: 0,
    restore_point: run.restore_point?.outcome ?? null,
  };
}
