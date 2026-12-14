import { useEffect, useState } from "react";
import type { CleanupItem_Serialize, CleanupOutcome, CleanupRecord_Serialize, CleanupScan_Serialize, DriveAction, OptimizeResult } from "../../shared/bindings";
import { appSize, clockTime, duration, storageSize } from "../../shared/format";
import { en } from "../../shared/i18n/en";
import type { Seg } from "../../shared/ui/Dial";
import { Modal } from "../../shared/ui/Overlay";
import { Dot, ErrorFlag, Facts, Group, Loading, Sheet, Switch, Under, type Fact } from "../../shared/ui/parts";
import { useFlow, type CleanupState } from "../../app/store";

const c = en.cleanup;

export const cleanupName = (id: string) => c.names[id] ?? id;

/** Windows' estimate of what the selection frees; unknown sizes count as nothing. */
export function selectedBytes(data: CleanupScan_Serialize, selected: string[]): number {
  return data.items.filter((i) => selected.includes(i.id)).reduce((n, i) => n + (i.bytes ?? 0), 0);
}

/** Nothing to remove: Windows measured it and found nothing. */
export const isClean = (item: CleanupItem_Serialize) => item.bytes === 0;

/** How a category shows on the ring: chosen is orange, chosen with a cost red. */
export function itemSeg(item: CleanupItem_Serialize, selected: string[]): Seg {
  if (!selected.includes(item.id)) return "dim";
  return item.cost !== null ? "red" : "ember";
}

export function outcomeSeg(outcome: CleanupOutcome | undefined): Seg {
  switch (outcome?.outcome) {
    case "done":
      return "ok";
    case "failed":
      return "red";
    case "cancelled":
      return "dim";
    default:
      return "wait";
  }
}

/** The change in free space; null when either side could not be read. */
export function freed(record: CleanupRecord_Serialize): number | null {
  return record.free_before === null || record.free_after === null ? null : record.free_after - record.free_before;
}

function sizeTag(item: CleanupItem_Serialize): string {
  if (item.bytes !== null) return appSize(item.bytes);
  return item.unavailable === "not_recorded" ? c.notReported : en.common.dash;
}

function how(item: CleanupItem_Serialize): string {
  if (item.id === "update.reset-base") return c.detail.dism;
  return item.id === "cache.shaders" ? c.detail.own : c.detail.handler;
}

function Details({ item }: { item: CleanupItem_Serialize }) {
  const d = c.detail;
  return (
    <dl className="more">
      <dt>{d.what}</dt>
      <dd>{c.about[item.id] ?? en.common.dash}</dd>
      {item.cost && (
        <>
          <dt>{d.cost}</dt>
          <dd className="hi">
            {c.costs[item.cost]}
            {item.irreversible && <small>{d.cannotUndo}</small>}
          </dd>
        </>
      )}
      <dt>{d.size}</dt>
      <dd className="num">
        {item.bytes !== null ? `${appSize(item.bytes)} · ${c.estimate}` : item.unavailable === "not_recorded" ? c.notReported : c.unknownSize}
      </dd>
      <dt>{d.how}</dt>
      <dd>{how(item)}</dd>
    </dl>
  );
}

function Row({ item, open, onToggle }: { item: CleanupItem_Serialize; open: boolean; onToggle: () => void }) {
  const selected = useFlow((s) => s.cleanup.selected);
  const toggleCleanup = useFlow((s) => s.toggleCleanup);
  const on = selected.includes(item.id);
  const name = cleanupName(item.id);
  return (
    <div className={`row${open ? " open" : ""}${on ? "" : " off"}`}>
      <Dot color={itemSeg(item, selected)} />
      <button className="t" aria-expanded={open} onClick={onToggle}>
        {name}
      </button>
      <span className={item.cost && on ? "tag red num" : "tag num"}>{sizeTag(item)}</span>
      <Switch on={on} label={name} onChange={(next) => toggleCleanup(item.id, next)} />
      <span className={item.cost ? "b warn" : "b"}>{item.cost ? c.costs[item.cost] : c.about[item.id]}</span>
      {open && <Details item={item} />}
    </div>
  );
}

function driveFacts(data: CleanupScan_Serialize): Fact[] {
  const d = data.drive;
  return d.free_bytes !== null && d.total_bytes !== null ? [{ text: c.freeOn(d.letter, storageSize(d.free_bytes), storageSize(d.total_bytes)) }] : [];
}

/** Windows' Optimize Drives gives no progress, so the dial counts the time it has run. */
function Optimizing({ action, drive }: { action: DriveAction; drive: string | undefined }) {
  const tickOptimize = useFlow((s) => s.tickOptimize);
  useEffect(() => {
    const timer = window.setInterval(tickOptimize, 1000);
    return () => window.clearInterval(timer);
  }, [tickOptimize]);
  return (
    <Under main>
      {drive && <Facts facts={[{ text: c.drive.what[action](drive) }]} />}
      <p className="note" aria-live="polite">
        {c.drive.runningNote}
      </p>
    </Under>
  );
}

/** What Optimize drive did; Windows reports nothing about the result beyond its exit code. */
function Optimized({ record, optimize }: { record: CleanupRecord_Serialize; optimize: OptimizeResult }) {
  const closeCleanupResult = useFlow((s) => s.closeCleanupResult);
  const seconds = Math.max(0, Math.round((Date.parse(record.finished_at) - Date.parse(record.started_at)) / 1000));
  const facts: Fact[] = [
    ...(Number.isFinite(seconds) ? [{ text: c.drive.took(duration(seconds)) }] : []),
    ...(record.free_after !== null ? [{ text: c.result.freeNow(storageSize(record.free_after)) }] : []),
  ];
  return (
    <Under main>
      <Facts facts={facts} />
      {optimize.outcome.outcome === "failed" ? <p className="flag">{optimize.outcome.message}</p> : <p className="note">{c.drive.notMeasured}</p>}
      <div className="acts">
        <button className="cta sm" autoFocus onClick={() => void closeCleanupResult()}>
          {c.result.done}
        </button>
      </div>
    </Under>
  );
}

/** While a cleanup or drive optimization runs: every chosen category with its state. */
function Running({ state }: { state: CleanupState }) {
  const stopCleanup = useFlow((s) => s.stopCleanup);
  const running = state.running;
  if (!running) return null;
  if (running.mode === "optimize") return <Optimizing action={running.action} drive={state.data?.drive.letter} />;
  const status = (id: string, index: number) => {
    const outcome = running.outcomes[id];
    if (outcome) return outcome.outcome === "done" ? c.running.done : outcome.outcome === "failed" ? c.running.failed : c.running.cancelled;
    return index === running.current ? c.running.busy : c.running.waiting;
  };
  const current = running.ids[running.current];
  return (
    <>
      <Under>
        <Facts facts={[{ text: c.running.of(Math.min(running.current + 1, running.ids.length), running.ids.length) }, ...(current ? [{ text: c.running.now(cleanupName(current)) }] : [])]} />
        <div className="acts">
          <button className="btn glass" disabled={running.stopping} onClick={() => void stopCleanup()}>
            {running.stopping ? c.running.stopping : c.running.stop}
          </button>
        </div>
      </Under>
      <Sheet title={c.running.title} sub={c.notPerformance} busy>
        <div className="list" aria-live="polite">
          {running.ids.map((id, index) => (
            <div className="row one" key={id} aria-busy={index === running.current && !running.outcomes[id] ? true : undefined}>
              <Dot color={running.outcomes[id] ? outcomeSeg(running.outcomes[id]) : index === running.current ? "hot" : "dim"} />
              <span className="t">{cleanupName(id)}</span>
              <span className="tag">{status(id, index)}</span>
            </div>
          ))}
        </div>
      </Sheet>
    </>
  );
}

/** While Windows measures: every category with something in it, the moment it is measured. */
function Scanning({ scanning }: { scanning: NonNullable<CleanupState["scanning"]> }) {
  const s = c.scanning;
  const found = scanning.found.filter((i) => !isClean(i));
  return (
    <>
      <Under>
        <Facts facts={[{ text: s.of(scanning.done, scanning.total) }]} />
      </Under>
      <Sheet title={s.title} sub={c.loadingNote} busy>
        <div className="list" aria-live="polite">
          {found.length === 0 ? (
            <Loading label={s.nothingYet} />
          ) : (
            found.map((item) => (
              <div className="row one found" key={item.id}>
                <Dot color={item.cost !== null || item.bytes === null ? "dim" : "ember"} />
                <span className="t">{cleanupName(item.id)}</span>
                <span className="tag num">{sizeTag(item)}</span>
              </div>
            ))
          )}
        </div>
      </Sheet>
    </>
  );
}

/** What the last cleanup or drive optimization did (16 §9.5). */
function Result({ record }: { record: CleanupRecord_Serialize }) {
  return record.optimize ? <Optimized record={record} optimize={record.optimize} /> : <Cleaned record={record} />;
}

function Cleaned({ record }: { record: CleanupRecord_Serialize }) {
  const closeCleanupResult = useFlow((s) => s.closeCleanupResult);
  const gained = freed(record);
  const problems = record.items.filter((i) => i.outcome.outcome === "failed");
  const stopped = record.items.some((i) => i.outcome.outcome === "cancelled");
  const skipped = record.items.reduce((n, i) => n + i.skipped_files, 0);
  const title = stopped ? c.result.stopped : problems.length > 0 ? c.result.partly : c.result.title;
  const facts: Fact[] = [
    ...(gained !== null && gained > 0 ? [{ text: c.result.freedFact(appSize(gained)), color: "ok" as const }] : []),
    ...(record.free_after !== null ? [{ text: c.result.freeNow(storageSize(record.free_after)) }] : []),
  ];
  return (
    <>
      <Under>
        <Facts facts={facts} />
        <div className="acts">
          <button className="cta sm" autoFocus onClick={() => void closeCleanupResult()}>
            {c.result.done}
          </button>
        </div>
      </Under>
      <Sheet title={title} sub={c.notPerformance}>
        <div className="list">
          {gained === null && <p className="note">{c.result.freedUnknown}</p>}
          {gained !== null && gained < 0 && <p className="note">{c.result.lessFree}</p>}
          {skipped > 0 && <p className="note num">{c.result.skipped(skipped)}</p>}
          {record.items.map((item) => (
            <div className="row" key={item.id}>
              <Dot color={outcomeSeg(item.outcome)} />
              <span className="t">{cleanupName(item.id)}</span>
              <span className="tag num">{item.estimate_bytes !== null ? appSize(item.estimate_bytes) : en.common.dash}</span>
              <span className="end">{item.outcome.outcome === "done" ? c.running.done : item.outcome.outcome === "failed" ? c.running.failed : c.running.cancelled}</span>
              {item.outcome.outcome === "failed" && <span className="b mono">{item.outcome.message}</span>}
            </div>
          ))}
        </div>
      </Sheet>
    </>
  );
}

/** Plan 16 §9: confirms a selection with a cost; Cancel has the focus. */
export function ConfirmCleanup({ onClose }: { onClose: () => void }) {
  const state = useFlow((s) => s.cleanup);
  const runCleanup = useFlow((s) => s.runCleanup);
  const data = state.data;
  if (!data) return null;
  const chosen = data.items.filter((i) => !isClean(i) && state.selected.includes(i.id));
  const costly = chosen.filter((i) => i.cost !== null);
  return (
    <Modal title={c.confirm.title} wide alert onClose={onClose}>
      <p className="num">{c.confirm.lede(chosen.length, appSize(selectedBytes(data, state.selected)))}</p>
      <div className="scroll">
        <dl className="costs">
          {costly.map((item) => (
            <div key={item.id} className="ct">
              <dt className={item.irreversible ? "red" : undefined}>{cleanupName(item.id)}</dt>
              <dd>{item.cost && c.costs[item.cost]}</dd>
            </div>
          ))}
        </dl>
      </div>
      <div className="acts">
        <button className="btn glass md" autoFocus onClick={onClose}>
          {c.confirm.cancel}
        </button>
        <button className="cta sm" onClick={() => void runCleanup()}>
          {c.confirm.go}
        </button>
      </div>
    </Modal>
  );
}

/** Plan 16: what Windows can remove from the system drive, and Optimize drive. */
export function Cleanup() {
  const state = useFlow((s) => s.cleanup);
  const loadCleanup = useFlow((s) => s.loadCleanup);
  const askCleanup = useFlow((s) => s.askCleanup);
  const optimizeDrive = useFlow((s) => s.optimizeDrive);
  const [open, setOpen] = useState<string | null>(null);
  const [showClean, setShowClean] = useState(false);

  if (state.running) return <Running state={state} />;
  if (state.result) return <Result record={state.result} />;
  if (state.scanning) return <Scanning scanning={state.scanning} />;

  const data = state.data;
  if (!data && state.error) {
    return (
      <Sheet title={c.title}>
        <div className="list">
          <ErrorFlag
            error={state.error}
            action={
              <button className="link" onClick={() => void loadCleanup(true)}>
                {en.common.retry}
              </button>
            }
          />
        </div>
      </Sheet>
    );
  }
  if (!data) {
    // The dial is the button (07b §10.2); nothing is measured until it is pressed.
    return (
      <Under main>
        <p className="hint wide">{c.idle.hint}</p>
      </Under>
    );
  }

  const bytes = selectedBytes(data, state.selected);
  const count = data.items.filter((i) => !isClean(i) && state.selected.includes(i.id)).length;
  const action = data.drive.action;
  const lowSpace =
    action === "defragment" && data.drive.free_bytes !== null && data.drive.total_bytes !== null && data.drive.free_bytes < data.drive.total_bytes * 0.15;
  const drive = (
    <button className="btn glass" title={c.drive.about[action]} disabled={state.loading} onClick={() => void optimizeDrive()}>
      {c.drive[action]}
    </button>
  );
  const rescan = (
    <button className="link" disabled={state.loading} onClick={() => void loadCleanup(true)}>
      {c.rescan}
    </button>
  );
  const dirty = data.items.filter((i) => !isClean(i));
  if (dirty.length === 0) {
    return (
      <Under main>
        <Facts facts={driveFacts(data)} />
        <div className="acts">
          {drive}
          {rescan}
        </div>
      </Under>
    );
  }

  const safe = dirty.filter((i) => i.cost === null);
  const costly = dirty.filter((i) => i.cost !== null);
  const clean = data.items.filter(isClean);
  const row = (item: CleanupItem_Serialize) => <Row key={item.id} item={item} open={open === item.id} onToggle={() => setOpen(open === item.id ? null : item.id)} />;
  return (
    <>
      <Under>
        <Facts facts={[...driveFacts(data), { text: count > 0 ? c.selectedCount(count) : c.nothingSelected }]} />
        <div className="acts">
          <button className="cta sm num" disabled={count === 0 || state.loading} onClick={askCleanup}>
            {bytes > 0 ? c.cleanUpSize(appSize(bytes)) : c.cleanUp}
          </button>
          {drive}
          {rescan}
        </div>
        {lowSpace && <p className="note">{c.drive.lowSpace}</p>}
      </Under>
      <Sheet title={c.title} sub={c.sub} busy={state.loading}>
        <div className="list">
          {state.error && <ErrorFlag error={state.error} />}
          {safe.length > 0 && <Group title={c.safe} note={safe.length} />}
          {safe.map(row)}
          {costly.length > 0 && <Group title={c.costly} note={costly.length} />}
          {costly.map(row)}
          {clean.length > 0 && (
            <>
              <Group
                title={c.clean}
                note={
                  <button className="link" aria-expanded={showClean} onClick={() => setShowClean(!showClean)}>
                    {showClean ? c.hideClean : c.showClean(clean.length)}
                  </button>
                }
              />
              {showClean &&
                clean.map((item) => (
                  <div className="row one q" key={item.id}>
                    <Dot color="dim" />
                    <span className="t">{cleanupName(item.id)}</span>
                    <span className="tag num">{appSize(0)}</span>
                  </div>
                ))}
            </>
          )}
          <p className="note">{c.notPerformance}</p>
        </div>
        <div className="sf num">{c.footer(clockTime(data.read_at))}</div>
      </Sheet>
    </>
  );
}
