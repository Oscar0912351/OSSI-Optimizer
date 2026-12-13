import { useState } from "react";
import type { AutostartEntry_Serialize, AutostartList_Serialize, Impact, KeptReason } from "../../shared/bindings";
import { appSize, clockTime, shortDate } from "../../shared/format";
import { en } from "../../shared/i18n/en";
import type { Seg } from "../../shared/ui/Dial";
import { Dot, ErrorFlag, Facts, Group, Loading, Sheet, Switch, Under, type Fact } from "../../shared/ui/parts";
import { useFlow } from "../../app/store";

const s = en.startup;
const RANK: Record<Impact, number> = { high: 3, medium: 2, low: 1 };

/** High impact first, then what uses the most memory now, then by name. */
export function sortEntries(entries: AutostartEntry_Serialize[]): AutostartEntry_Serialize[] {
  const rank = (e: AutostartEntry_Serialize) => (e.at_sign_in ? RANK[e.at_sign_in.level] : 0);
  return [...entries].sort((a, b) => rank(b) - rank(a) || (b.now?.memory_bytes ?? 0) - (a.now?.memory_bytes ?? 0) || a.name.localeCompare(b.name));
}

/** The dot says the impact at sign-in; an app that is off is dark. */
export function impactSeg(entry: AutostartEntry_Serialize): Seg {
  if (!entry.enabled) return "dim";
  switch (entry.at_sign_in?.level) {
    case "high":
      return "ember";
    case "medium":
      return "hot";
    case "low":
      return "ok";
    default:
      return "wait";
  }
}

/** Kept by All in for a reason that has a price when turned off (15 §10 F1). */
function warning(entry: AutostartEntry_Serialize): string | null {
  if (entry.all_in.kind !== "keeps" || entry.all_in.reason === "unsigned") return null;
  return s.warn[entry.all_in.reason as Exclude<KeptReason, "unsigned">];
}

function numbers(entry: AutostartEntry_Serialize): string {
  const signIn = entry.at_sign_in;
  return [
    entry.publisher,
    signIn ? `${s.cpu(signIn.cpu_ms)} · ${s.read(appSize(signIn.disk_bytes))}` : null,
    entry.now ? s.running(appSize(entry.now.memory_bytes)) : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

function Details({ entry, live }: { entry: AutostartEntry_Serialize; live: boolean }) {
  const d = s.detail;
  const signIn = entry.at_sign_in;
  return (
    <dl className="more">
      {warning(entry) && (
        <>
          <dt>{d.price}</dt>
          <dd className="hi">{warning(entry)}</dd>
        </>
      )}
      <dt>{entry.source === "packaged" ? d.folder : d.program}</dt>
      <dd className="mono">{entry.program ?? en.common.dash}</dd>
      <dt>{d.source}</dt>
      <dd>{s.sources[entry.source]}</dd>
      <dt>{d.publisher}</dt>
      <dd>{entry.publisher ?? d.unsigned}</dd>
      <dt>{d.atSignIn}</dt>
      <dd className="num">
        {signIn ? `${s.impact[signIn.level]} · ${s.cpu(signIn.cpu_ms)} · ${s.read(appSize(signIn.disk_bytes))}` : s.impact.none}
        <small>{signIn ? d.averageOf(signIn.sign_ins) : d.notMeasured}</small>
      </dd>
      <dt>{d.now}</dt>
      <dd className="num">{!live ? d.nowUnknown : entry.now ? `${s.processes(entry.now.processes)} · ${appSize(entry.now.memory_bytes)}` : s.notRunning}</dd>
      <dt>{d.allIn}</dt>
      <dd>{entry.all_in.kind === "turns_off" ? d.turnsOff : entry.all_in.kind === "keeps" ? d.keeps[entry.all_in.reason] : d.untouched}</dd>
      {entry.by_policy && (
        <>
          <dt>{d.policy}</dt>
          <dd>{d.policyBody}</dd>
        </>
      )}
    </dl>
  );
}

function Row({ entry, live, open, onToggle }: { entry: AutostartEntry_Serialize; live: boolean; open: boolean; onToggle: () => void }) {
  const pending = useFlow((st) => st.autostart.pending.includes(entry.id));
  const setAutostart = useFlow((st) => st.setAutostart);
  // Turned off although All in keeps it: the price stays in view (15 §10 F1).
  const warn = entry.enabled ? null : warning(entry);
  const level = entry.at_sign_in?.level;
  return (
    <div className={`row${open ? " open" : ""}${entry.enabled ? "" : " off"}`} aria-busy={pending || undefined}>
      <Dot color={impactSeg(entry)} />
      <button className="t" aria-expanded={open} onClick={onToggle}>
        {entry.name}
      </button>
      <span className={entry.by_policy || !level ? "tag q num" : level === "high" && entry.enabled ? "tag hi num" : "tag num"}>{entry.by_policy ? s.byPolicy : s.impact[level ?? "none"]}</span>
      <Switch on={entry.enabled} label={entry.name} disabled={pending || entry.by_policy} onChange={(on) => void setAutostart(entry.id, on)} />
      <span className={warn ? "b warn" : "b num"}>{warn ?? (numbers(entry) || s.detail.unsigned)}</span>
      {open && <Details entry={entry} live={live} />}
    </div>
  );
}

/** Windows' record is old, missing or cannot be read: say so, and offer to start it (15 §4, F2). */
function RecordFlag({ data }: { data: AutostartList_Serialize }) {
  const starting = useFlow((st) => st.autostart.starting);
  const startRecording = useFlow((st) => st.startRecording);
  const record = data.record;
  if (record.unavailable) {
    return (
      <div className="flag info">
        <b>{s.record.unreadable}</b>
      </div>
    );
  }
  const recorder = record.recorder;
  if (recorder === "running" && !record.stale && record.newest) return null;
  const canStart = recorder === "stopped" || recorder === "unknown";
  const body =
    recorder === "stopped" || recorder === "unknown"
      ? s.record.stopped
      : recorder === "disabled"
        ? s.record.disabled
        : recorder === "missing"
          ? s.record.missing
          : record.newest
            ? s.record.old
            : s.record.started;
  return (
    <div className="flag info">
      <b className="num">{record.newest ? s.record.stale(shortDate(record.newest)) : s.record.none}</b>
      <span>{body}</span>
      {canStart && (
        <button className="link" disabled={starting} onClick={() => void startRecording()}>
          {starting ? s.record.starting : s.record.startRecording}
        </button>
      )}
    </div>
  );
}

function facts(data: AutostartList_Serialize): Fact[] {
  const on = data.entries.filter((e) => e.enabled);
  const high = on.filter((e) => e.at_sign_in?.level === "high").length;
  const memory = on.reduce((n, e) => n + (e.now?.memory_bytes ?? 0), 0);
  return [
    ...(high > 0 ? [{ text: s.highCount(high), color: "ember" as const }] : []),
    ...(data.live && memory > 0 ? [{ text: s.inUseNow(appSize(memory)) }] : []),
    {
      text: data.record.newest ? s.recordedOn(shortDate(data.record.newest)) : s.notRecorded,
    },
  ];
}

/** Plan 15: every app that starts at sign-in, what it costs, and a switch. */
export function Startup() {
  const state = useFlow((st) => st.autostart);
  const loadAutostart = useFlow((st) => st.loadAutostart);
  const [open, setOpen] = useState<string | null>(null);
  const data = state.data;

  if (!data) {
    return (
      <Sheet title={s.title} busy={!state.error}>
        {state.error ? (
          <div className="list">
            <ErrorFlag
              error={state.error}
              action={
                <button className="link" onClick={() => void loadAutostart()}>
                  {en.common.retry}
                </button>
              }
            />
          </div>
        ) : (
          <Loading label={s.loading} />
        )}
      </Sheet>
    );
  }

  const refresh = (
    <button className="btn glass" disabled={state.loading} onClick={() => void loadAutostart()}>
      {s.refresh}
    </button>
  );
  if (data.entries.length === 0) {
    return (
      <Under main>
        <div className="acts">{refresh}</div>
      </Under>
    );
  }

  const sorted = sortEntries(data.entries);
  const on = sorted.filter((e) => e.enabled);
  const off = sorted.filter((e) => !e.enabled);
  const row = (entry: AutostartEntry_Serialize) => (
    <Row key={entry.id} entry={entry} live={data.live} open={open === entry.id} onToggle={() => setOpen(open === entry.id ? null : entry.id)} />
  );
  return (
    <>
      <Under>
        <Facts facts={facts(data)} />
        <div className="acts">{refresh}</div>
      </Under>
      <Sheet title={s.title} sub={s.sub} busy={state.loading}>
        <div className="list clip">
          {state.error && <ErrorFlag error={state.error} />}
          <RecordFlag data={data} />
          {data.packaged_unavailable && <p className="note">{s.packagedUnavailable}</p>}
          {!data.live && <p className="note">{s.liveUnavailable}</p>}
          {on.length > 0 && <Group title={s.on} note={on.length} />}
          {on.map(row)}
          {off.length > 0 && <Group title={s.off} note={off.length} />}
          {off.map(row)}
        </div>
        <div className="sf num">{s.footer(clockTime(data.read_at))}</div>
      </Sheet>
    </>
  );
}
