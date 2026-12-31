import type { Edition, MetricId, NvidiaSetting, OpValue, OsInfo, PlanKind, Probe, SystemProfile, Target_Serialize } from "./bindings";
import { en } from "./i18n/en";

/** The value when the engine knows it. */
export function known<T>(probe: Probe<T>): T | undefined {
  return "known" in probe ? probe.known : undefined;
}

const integer = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
const oneDecimal = new Intl.NumberFormat("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const date = new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric", year: "numeric" });

const EDITIONS: Record<Edition, string> = {
  home: "Home",
  pro: "Pro",
  education: "Education",
  enterprise: "Enterprise",
  other: "",
};

/** `Windows 11 Pro 26H2` */
export function windowsName(os: OsInfo): string {
  const edition = known(os.edition);
  return [os.build >= 22000 ? "Windows 11" : "Windows 10", edition ? EDITIONS[edition] : "", known(os.display_version) ?? ""]
    .filter(Boolean)
    .join(" ");
}

/** `build 26300.9974` */
export function windowsBuild(os: OsInfo): string {
  const ubr = known(os.ubr);
  return `build ${os.build}${ubr === undefined ? "" : `.${ubr}`}`;
}

export function shortDate(iso: string): string {
  const at = new Date(iso);
  return Number.isNaN(at.getTime()) ? en.common.dash : date.format(at);
}

/** Decimal gigabytes, as drive makers and Windows Settings count storage. */
export function storageSize(bytes: number): string {
  return bytes >= 1e12 ? `${oneDecimal.format(bytes / 1e12)} TB` : `${integer.format(bytes / 1e9)} GB`;
}

/** An app's memory or disk use in binary units, as Task Manager shows it: `570 MB`, `1.2 GB`, `48 KB`. */
export function appSize(bytes: number): string {
  if (bytes >= 2 ** 30) return `${oneDecimal.format(bytes / 2 ** 30)} GB`;
  if (bytes >= 10 * 2 ** 20) return `${integer.format(bytes / 2 ** 20)} MB`;
  if (bytes >= 2 ** 20) return `${oneDecimal.format(bytes / 2 ** 20)} MB`;
  return `${integer.format(Math.max(0, bytes) / 1024)} KB`;
}

/** Binary gigabytes, as memory is sold. */
export function memorySize(bytes: number): string {
  return `${integer.format(bytes / 2 ** 30)} GB`;
}

/** `Ryzen 7 7700X` from `AMD Ryzen 7 7700X 8-Core Processor`. */
export function cpuName(brand: string): string {
  return brand
    .replace(/\((R|TM)\)/gi, "")
    .replace(/^(AMD|Intel)\s+/i, "")
    .replace(/\s+\d+-Core Processor$/i, "")
    .replace(/\s+(CPU\s+)?@.*$/i, "")
    .replace(/\s+Processor$/i, "")
    .replace(/\s{2,}/g, " ")
    .trim();
}

/** `GeForce RTX 4070` from `NVIDIA GeForce RTX 4070`. */
export function gpuName(name: string): string {
  return name.replace(/^(NVIDIA|AMD|Intel\(R\)|Intel)\s+/i, "").trim();
}

/** The compact hardware line on the plan screen (07 §1.2). */
export function hardwareLine(profile: SystemProfile): { cpu?: string; gpu?: string; memory?: string; memoryKind?: string } {
  const brand = known(profile.cpu.brand);
  const gpus = known(profile.gpus) ?? [];
  const gpu = gpus.find((g) => known(g.kind) === "discrete") ?? gpus[0];
  const gpuLabel = gpu ? known(gpu.name) : undefined;
  const modules = known(profile.memory.modules);
  const total = modules?.length ? modules.reduce((sum, m) => sum + m.size_bytes, 0) : known(profile.memory.total_bytes);
  const first = modules?.[0];
  const kind = first ? known(first.kind) : undefined;
  const speed = first ? known(first.configured_speed_mts) ?? known(first.speed_mts) : undefined;
  return {
    cpu: brand ? cpuName(brand) : undefined,
    gpu: gpuLabel ? gpuName(gpuLabel) : undefined,
    memory: total === undefined ? undefined : memorySize(total),
    memoryKind: kind && kind !== "other" ? `${kind.toUpperCase()}${speed ? `-${speed}` : ""}` : undefined,
  };
}

const dateTime = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});
const clock = new Intl.DateTimeFormat("en-US", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const twoDecimals = new Intl.NumberFormat("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const signed = (format: Intl.NumberFormat, value: number) =>
  `${value > 0 ? "+" : value < 0 ? "−" : ""}${format.format(Math.abs(value))}`;

const PLAN_NAMES: Record<PlanKind, string> = { optimized: en.plans.optimized, all_in: en.plans.allIn, extreme: en.plans.extreme };

export function planName(kind: PlanKind): string {
  return PLAN_NAMES[kind];
}

/** Every plan, mildest first, as choices. */
export const PLAN_CHOICES = (["optimized", "all_in", "extreme"] as const).map((value) => ({ value, label: PLAN_NAMES[value] }));

/** `Dec 6, 2026, 01:49` */
export function longDate(iso: string | null): string {
  const at = iso ? new Date(iso) : null;
  return at && !Number.isNaN(at.getTime()) ? dateTime.format(at) : en.common.dash;
}

/** `14:22` */
export function clockTime(iso: string | null): string {
  const at = iso ? new Date(iso) : null;
  return at && !Number.isNaN(at.getTime()) ? clock.format(at) : en.common.dash;
}

/** Human-readable age of a scan snapshot, e.g. `just now`, `12m ago`, `3h ago`. */
export function snapshotAge(iso: string | null, now = Date.now()): string {
  const at = iso ? new Date(iso) : null;
  if (!at || Number.isNaN(at.getTime())) return "";
  const mins = Math.max(0, Math.floor((now - at.getTime()) / 60_000));
  if (mins < 1) return en.profile.justNow;
  if (mins < 60) return en.profile.minutesAgo(mins);
  const hours = Math.floor(mins / 60);
  if (hours < 24) return en.profile.hoursAgo(hours);
  return en.profile.daysAgo(Math.floor(hours / 24));
}

/** `3m 42s`, `9s` */
export function duration(seconds: number): string {
  const m = Math.floor(seconds / 60);
  const s = seconds % 60;
  return m > 0 ? `${m}m ${s}s` : `${s}s`;
}

/** A metric in its unit (06 §3): %, MB shown as GB, counts and seconds. */
export function metricValue(id: MetricId, value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return en.common.dash;
  switch (id) {
    case "cpu_idle":
      return `${oneDecimal.format(value)} %`;
    case "dpc":
    case "interrupt":
      return `${twoDecimals.format(value)} %`;
    case "mem_used":
      return `${oneDecimal.format(value / 1024)} GB`;
    case "processes":
    case "services":
      return integer.format(value);
    default:
      return `${oneDecimal.format(value)} s`;
  }
}

/** The difference after − before, signed, in the metric's unit. */
export function metricChange(id: MetricId, change: number): string {
  switch (id) {
    case "cpu_idle":
      return `${signed(oneDecimal, change)} pp`;
    case "dpc":
    case "interrupt":
      return `${signed(twoDecimals, change)} pp`;
    case "mem_used":
      return Math.abs(change) >= 1024 ? `${signed(oneDecimal, change / 1024)} GB` : `${signed(integer, change)} MB`;
    case "processes":
    case "services":
      return signed(integer, change);
    default:
      return `${signed(oneDecimal, change)} s`;
  }
}

/** A value the engine read or will write, as plain text (07 §5.4 "Now", "After"). */
export function opValue(target: Target_Serialize, value: OpValue): string {
  switch (value.kind) {
    case "absent":
      if (target.type === "nvidia_profile") return en.detail.driverDefault;
      return target.type === "app_package" ? en.detail.removed : en.detail.absent;
    case "bool":
      if (target.type === "display") return value.value ? en.detail.highestRate : en.detail.lowerRate;
      return value.value ? en.detail.on : en.detail.off;
    case "dword":
      if (target.type === "nvidia_profile") return nvidiaValue(target.setting, value.value);
      return String(value.value);
    case "megahertz":
      return value.value === 0 ? en.detail.stockClock : `${signed(integer, value.value)} MHz`;
    case "text":
      return target.type === "service" ? (en.detail.serviceStartup[value.value] ?? value.value) : value.value;
    case "package":
      return en.detail.installed;
    case "multi_string":
      return value.value.join(", ");
    case "binary":
      return value.value.map((b) => b.toString(16).padStart(2, "0")).join(" ");
    default:
      return String(value.value);
  }
}

/** An NVIDIA driver value in the words of NVIDIA's own control panel. */
function nvidiaValue(setting: NvidiaSetting, value: number): string {
  switch (setting) {
    case "max_prerendered_frames":
      return value === 0 ? en.detail.gameDecides : en.detail.frames(value);
    case "ultra_low_latency":
      return value ? en.detail.on : en.detail.off;
    case "low_latency_panel_state":
      return en.detail.lowLatencyModes[value] ?? String(value);
    case "smooth_motion":
      return value ? en.detail.on : en.detail.off;
    case "resizable_bar":
      return en.detail.resizableBar[value] ?? String(value);
  }
}

const HIVES = { machine: "HKLM", user: "HKCU" } as const;

/** Where a change is written, for the details drawer. */
export function targetPlace(target: Target_Serialize): string {
  switch (target.type) {
    case "registry":
      return `${HIVES[target.hive]}\${target.key} · ${target.name}`;
    case "registry_field":
      return `${HIVES[target.hive]}\${target.key} · ${target.name} · ${target.field}`;
    case "power_mode":
      return "Power mode (plugged in)";
    case "active_power_scheme":
      return "Active power plan";
    case "device":
      return `${known(target.adapter) ?? target.instance} · ${target.keyword}`;
    case "scheduled_task":
      return target.path;
    case "volume":
      return `fsutil · ${target.setting}`;
    case "defender_preference":
      return `Defender · ${target.name}`;
    case "optional_feature":
      return `Windows feature · ${target.name}`;
    case "startup_entry":
      return `Startup · ${target.name}`;
    case "app_package":
      return target.family;
    case "disk_encryption":
      return "System drive encryption";
    case "service":
      return `Windows service · ${target.name}`;
    case "display":
      return `Display · ${known(target.monitor) ?? target.device}`;
    case "nvidia_profile":
      return `NVIDIA driver, global profile · ${en.detail.nvidiaSettings[target.setting]}`;
    case "gpu_clock":
      return `${known(target.name) ?? "NVIDIA graphics"} · ${en.detail.clocks[target.domain]}`;
    case "radeon_gpu":
      return `${known(target.name) ?? "Radeon graphics"} · ${en.detail.radeonSettings[target.setting]}`;
  }
}

/** `learn.microsoft.com` */
export function hostOf(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
}

/** The last part of a source's path, so two pages on one site can be told apart. */
export function pathTail(url: string): string {
  try {
    return decodeURIComponent(new URL(url).pathname.split("/").filter(Boolean).pop() ?? "");
  } catch {
    return "";
  }
}
