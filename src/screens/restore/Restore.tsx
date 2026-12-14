import { useState } from "react";
import type { RestorePointList_Serialize, RestorePoint_Serialize, WindowsPoint_Serialize } from "../../shared/bindings";
import { appSize, clockTime, longDate, shortDate } from "../../shared/format";
import { en } from "../../shared/i18n/en";
import type { Seg } from "../../shared/ui/Dial";
import { Modal } from "../../shared/ui/Overlay";
import { Dot, ErrorFlag, Facts, Loading, Sheet, Under, type Fact } from "../../shared/ui/parts";
import { useFlow } from "../../app/store";

const r = en.restore;

/** OSSI's own points are ember, Windows' others green (17 §7). */
export function pointSeg(point: WindowsPoint_Serialize): Seg {
  return point.by_ossi ? "ember" : "ok";
}

export function pointName(point: WindowsPoint_Serialize): string {
  return point.name.trim() || r.unnamed;
}

/** Create needs System Protection on; unknown is tried, and Windows' answer is shown. */
export function canCreate(data: RestorePointList_Serialize): boolean {
  return data.protection === "on" || data.protection === "unknown";
}

function facts(data: RestorePointList_Serialize): Fact[] {
  const newest = data.points[0];
  return [
    { text: r.protection[data.protection](data.drive), color: data.protection === "on" ? "ok" : data.protection === "unknown" ? undefined : "ember" },
    ...(data.space ? [{ text: r.space(appSize(data.space.used_bytes), data.space.max_bytes === null ? null : appSize(data.space.max_bytes)) }] : []),
    ...(newest?.created_at ? [{ text: r.newest(shortDate(newest.created_at)) }] : []),
  ];
}

/** What the last Create did (05 §4 outcomes). Created is a toast; the rest stay in view. */
function CreatedFlag({ point }: { point: RestorePoint_Serialize }) {
  const openExternal = useFlow((s) => s.openExternal);
  if (point.outcome === "created") return <p className="note num">{r.result.created(clockTime(point.created_at))}</p>;
  const text =
    point.outcome === "reused"
      ? r.result.reused(longDate(point.created_at))
      : point.outcome === "disabled"
        ? r.result.disabled
        : r.result.failed(point.code === null ? en.common.dash : `0x${(point.code >>> 0).toString(16).padStart(8, "0")}`);
  return (
    <div className="flag info">
      <span className="num">{text}</span>
      <button className="link" onClick={() => void openExternal({ target: "system_protection" })}>
        {r.openProtection}
      </button>
    </div>
  );
}

function OffFlag({ data }: { data: RestorePointList_Serialize }) {
  const openExternal = useFlow((s) => s.openExternal);
  if (data.protection === "off_by_policy") {
    return (
      <div className="flag info">
        <b>{r.off.policy(data.drive)}</b>
        <span>{r.off.policyBody}</span>
      </div>
    );
  }
  if (data.protection !== "off") return null;
  return (
    <div className="flag info">
      <b>{r.off.title(data.drive)}</b>
      <span>{r.off.body}</span>
      <button className="link" onClick={() => void openExternal({ target: "system_protection" })}>
        {r.openProtection}
      </button>
    </div>
  );
}

function Row({ point, open, onToggle }: { point: WindowsPoint_Serialize; open: boolean; onToggle: () => void }) {
  const deleting = useFlow((s) => s.restore.deleting);
  const busy = useFlow((s) => s.restore.creating || s.restore.deleting !== null);
  const setOverlay = useFlow((s) => s.setOverlay);
  const openHistoryRun = useFlow((s) => s.openHistoryRun);
  const d = r.detail;
  const kind = point.by_ossi ? r.ossi : r.kinds[point.kind];
  return (
    <div className={`row${open ? " open" : ""}`} aria-busy={deleting === point.sequence || undefined}>
      <Dot color={pointSeg(point)} />
      <button className="t" aria-expanded={open} onClick={onToggle}>
        {pointName(point)}
      </button>
      <span className="tag num">{longDate(point.created_at)}</span>
      <span className="b">{kind}</span>
      {open && (
        <dl className="more">
          <dt>{d.type}</dt>
          <dd>{r.kinds[point.kind]}</dd>
          <dt>{d.created}</dt>
          <dd className="num">{longDate(point.created_at)}</dd>
          <dt>{d.number}</dt>
          <dd className="num">{point.sequence}</dd>
          {point.run && (
            <>
              <dt>{d.run}</dt>
              <dd>
                {d.runBody}{" "}
                <button className="link" onClick={() => void openHistoryRun(point.run as string)}>
                  {d.openRun}
                </button>
              </dd>
            </>
          )}
          <dt />
          <dd>
            <button className="mini" disabled={busy} onClick={() => setOverlay({ name: "confirm_delete_point", sequence: point.sequence })}>
              {deleting === point.sequence ? d.deleting : d.delete}
            </button>
          </dd>
        </dl>
      )}
    </div>
  );
}

/** 17 §3: a name, then Windows works; the dialog cannot close until it answers. */
export function CreatePoint({ onClose }: { onClose: () => void }) {
  const creating = useFlow((s) => s.restore.creating);
  const createPoint = useFlow((s) => s.createPoint);
  const c = r.createDialog;
  const [name, setName] = useState<string>(c.defaultName);
  const length = [...name.trim()].length;
  const valid = length > 0 && length <= 64;
  return (
    <Modal title={c.title} onClose={creating ? undefined : onClose}>
      <p>{c.body}</p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (valid && !creating) void createPoint(name);
        }}
      >
        <label className="field">
          <span>{c.label}</span>
          <input value={name} maxLength={64} autoFocus disabled={creating} spellCheck={false} aria-invalid={!valid || undefined} onChange={(e) => setName(e.target.value)} />
        </label>
        {!valid && <p className="note">{c.invalid}</p>}
        <div className="acts">
          <button type="button" className="btn glass md" disabled={creating} onClick={onClose}>
            {en.common.cancel}
          </button>
          <button type="submit" className="cta sm" disabled={!valid || creating}>
            {creating ? c.going : c.go}
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** 17 §4: any point, Windows' own too, after this. */
export function ConfirmDeletePoint({ sequence, onClose }: { sequence: number; onClose: () => void }) {
  const point = useFlow((s) => s.restore.data?.points.find((p) => p.sequence === sequence));
  const deletePoint = useFlow((s) => s.deletePoint);
  if (!point) return null;
  const c = r.deleteDialog;
  return (
    <Modal title={c.title} alert onClose={onClose}>
      <p>
        <b>{pointName(point)}</b> <span className="num">· {longDate(point.created_at)}</span>
      </p>
      <p>{c.body}</p>
      <div className="acts">
        <button className="btn glass md" autoFocus onClick={onClose}>
          {en.common.cancel}
        </button>
        <button className="cta sm" onClick={() => void deletePoint(sequence)}>
          {c.go}
        </button>
      </div>
    </Modal>
  );
}

/** Plan 17: Windows' restore points, create one, delete one, and Windows' own restore. */
export function Restore() {
  const state = useFlow((s) => s.restore);
  const loadRestore = useFlow((s) => s.loadRestore);
  const setOverlay = useFlow((s) => s.setOverlay);
  const openExternal = useFlow((s) => s.openExternal);
  const [open, setOpen] = useState<number | null>(null);
  const data = state.data;

  if (!data) {
    return (
      <Sheet title={r.title} busy={!state.error}>
        {state.error ? (
          <div className="list">
            <ErrorFlag
              error={state.error}
              action={
                <button className="link" onClick={() => void loadRestore()}>
                  {en.common.retry}
                </button>
              }
            />
          </div>
        ) : (
          <Loading label={r.loading} />
        )}
      </Sheet>
    );
  }

  const busy = state.loading || state.creating || state.deleting !== null;
  const acts = (
    <div className="acts">
      <button className="cta sm" disabled={busy || !canCreate(data)} onClick={() => setOverlay({ name: "create_point" })}>
        {r.create}
      </button>
      <button className="btn glass" onClick={() => void openExternal({ target: "system_restore" })}>
        {r.openRestore}
      </button>
      <button className="btn glass" disabled={busy} onClick={() => void loadRestore()}>
        {r.refresh}
      </button>
    </div>
  );
  if (data.points.length === 0 && !state.error && !state.created && data.protection === "on") {
    return <Under main>{acts}</Under>;
  }

  return (
    <>
      <Under>
        <Facts facts={facts(data)} />
        {acts}
      </Under>
      <Sheet title={r.title} sub={r.sub} busy={busy}>
        <div className="list clip">
          {state.error && <ErrorFlag error={state.error} />}
          {state.created && <CreatedFlag point={state.created} />}
          <OffFlag data={data} />
          {data.points.length === 0 && <p className="note">{r.emptyBody}</p>}
          {data.points.map((point) => (
            <Row key={point.sequence} point={point} open={open === point.sequence} onToggle={() => setOpen(open === point.sequence ? null : point.sequence)} />
          ))}
        </div>
        <div className="sf num">{r.footer(clockTime(data.read_at))}</div>
      </Sheet>
    </>
  );
}
