import { useRef, useState } from "react";
import type { Comparison_Serialize, MetricId, RestorePoint_Serialize, RunItem_Serialize, RunReport_Serialize } from "../../shared/bindings";
import { clockTime, known, longDate, metricChange, metricValue, planName } from "../../shared/format";
import { en, tweakTitle } from "../../shared/i18n/en";
import { Arrow } from "../../shared/ui/icons";
import { Dot, Facts, Group, Sheet, Under, type Fact } from "../../shared/ui/parts";
import { reportSeg } from "../../app/dial";
import { useFlow } from "../../app/store";
import { bucketOf, driftedAs, reportSummary, statusText, undoneAs, type Bucket } from "./status";
import { StatusText } from "./StatusText";

type Props = {
  report: RunReport_Serialize;
  /** After a run on the Optimize page, or opened from History. */
  context: "run" | "history";
};

const TABLE: MetricId[] = ["cpu_idle", "dpc", "interrupt", "mem_used", "processes", "services", "boot_total"];
const IDLE_NOTES = new Set(["skipped", "disturbed", "different_power_source", "shortly_after_start", "conditions_unknown"]);
const PENDING = ["pending_reboot", "pending_sign_out", "in_progress"];

function restoreLine(point: RestorePoint_Serialize | null, hasItems: boolean): { text: string; warn: boolean } | null {
  if (!point) return hasItems ? { text: en.report.restore.none, warn: false } : null;
  switch (point.outcome) {
    case "created":
      return { text: en.report.restore.created(clockTime(point.created_at)), warn: false };
    case "reused":
      return { text: en.report.restore.reused(clockTime(point.created_at)), warn: false };
    case "disabled":
      return { text: en.report.restore.disabled, warn: true };
    case "failed":
      return {
        text: en.report.restore.failed(point.code === null ? en.common.dash : `0x${(point.code >>> 0).toString(16).padStart(8, "0")}`),
        warn: true,
      };
  }
}

function value(probe: Comparison_Serialize["before"]): number | null {
  return known(probe) ?? null;
}

function Verdict({ c }: { c: Comparison_Serialize }) {
  if (c.note === "same_boot" || c.note === "not_full_boot") return <span>{en.report.notes[c.note]}</span>;
  const change = c.change ?? null;
  switch (c.verdict) {
    case "better":
      return <span className="good">{change !== null ? `${metricChange(c.id, change)} · ` : ""}{en.report.better}</span>;
    case "worse":
      return <span className="bad">{change !== null ? `${metricChange(c.id, change)} · ` : ""}{en.report.worse}</span>;
    case "observed":
      return <span className="obs">{change !== null ? `${metricChange(c.id, change)} · ` : ""}{en.report.observed}</span>;
    case "no_difference":
      return <span>{en.report.noChange}</span>;
    case "unavailable":
      return <span>{en.common.dash}</span>;
  }
}

function MetricsTable({ rows, rated }: { rows: Comparison_Serialize[]; rated: boolean }) {
  return (
    <table className="mt num">
      <thead>
        <tr>
          <th scope="col">{en.report.metric}</th>
          <th scope="col" className="v">
            {en.report.before}
          </th>
          <th scope="col" className="v">
            {en.report.after}
          </th>
          {rated && (
            <th scope="col" className="d">
              {en.report.change}
            </th>
          )}
        </tr>
      </thead>
      <tbody>
        {rows.map((c) => (
          <tr key={c.id}>
            <th scope="row">{en.report.metrics[c.id]}</th>
            <td className="v was">{metricValue(c.id, value(c.before))}</td>
            <td className="v">{metricValue(c.id, value(c.after))}</td>
            {rated && (
              <td className="d">
                <Verdict c={c} />
              </td>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

/** 06 §8, Task 11: reason before raw numbers when comparison is invalid/unrated; neutral deltas for processes/services. */
function Measured({ report }: { report: RunReport_Serialize }) {
  const [showRaw, setShowRaw] = useState(false);
  const { before } = report.run.measurements;
  const rows = report.comparisons?.filter((c) => TABLE.includes(c.id)) ?? [];
  const idleNote = rows.find((c) => c.note && IDLE_NOTES.has(c.note))?.note;
  const rated = rows.some((c) => c.verdict !== "unavailable");
  const hasAnyValue = rows.some((c) => value(c.before) !== null || value(c.after) !== null);
  return (
    <section>
      <Group title={en.report.measured} note={en.report.measuredSub} />
      {rows.length === 0 ? (
        <p className="note">{before === null || before.status === "skipped" ? en.report.notMeasured : en.report.afterSkipped}</p>
      ) : !rated ? (
        <>
          <div className="flag info" data-comparison-invalid="true">
            <b>{en.report.comparisonNotRated}</b>
            <span>{idleNote ? en.report.notes[idleNote] : en.report.notEnoughData}</span>
            {hasAnyValue && (
              <button className="link" aria-expanded={showRaw} onClick={() => setShowRaw(!showRaw)}>
                {showRaw ? en.report.hideRawMeasurements : en.report.showRawMeasurements}
              </button>
            )}
          </div>
          {showRaw && <MetricsTable rows={rows} rated={false} />}
        </>
      ) : (
        <MetricsTable rows={rows} rated />
      )}
    </section>
  );
}

function headline(items: RunItem_Serialize[], date: string): string {
  const applied = items.filter((i) => i.status === "applied").length;
  if (items.length === 0) return en.report.nothing;
  return applied === items.length ? en.report.allVerified(applied, date) : en.report.someVerified(applied, items.length, date);
}

const PRIORITY_BUCKETS: Bucket[] = ["problems", "waiting"];
const DETAIL_BUCKETS: Bucket[] = ["applied", "superseded", "undone", "skipped"];

function ItemRow({ report, item }: { report: RunReport_Serialize; item: RunItem_Serialize }) {
  const undoTweak = useFlow((s) => s.undoTweak);
  const undoingTweak = useFlow((s) => s.undoingTweak);
  const openExternal = useFlow((s) => s.openExternal);
  const run = report.run;
  const undone = undoneAs(run, item);
  const drifted = driftedAs(run, item);
  const bucket = bucketOf(run, item, report.owned);
  const undoable = report.owned.undoable.includes(item.tweak);
  const irreversible = report.owned.irreversible.includes(item.tweak);
  const targets = item.snapshot?.ops.length ?? 0;
  const title = tweakTitle(item.tweak);
  const status = undone
    ? run.undo.some((u) => u.tweak === item.tweak && u.after_crash)
      ? en.status.offAfterCrash
      : undone === "restored"
      ? en.status.undone
      : en.status.undonePending
    : drifted
      ? en.status.drifted
      : bucket === "superseded"
        ? en.status.superseded
        : statusText(item.status);
  const manual = irreversible ? (item.tweak.startsWith("apps.remove.") ? en.report.reinstall : en.tweaks[item.tweak]?.body) : null;
  const body = item.error ? null : (manual ?? en.tweaks[item.tweak]?.body);
  const tamper = undone !== null && item.tweak === "security.defender-realtime.off";
  const tagParts = [
    targets > 1 ? en.plans.targetsCount(targets) : null,
    irreversible ? en.costs.irreversible : null,
  ].filter(Boolean);
  return (
    <li className="row">
      <Dot color={reportSeg(run, item, report.owned)} />
      <span className="t">{title}</span>
      {tagParts.length > 0 && <span className="tag num">{tagParts.join(" · ")}</span>}
      {drifted && undoable ? (
        <button
          className="mini end"
          disabled={undoingTweak !== null}
          onClick={() => void undoTweak(run.id, item.tweak, true)}
        >
          {undoingTweak === item.tweak ? en.report.undoing : en.undo.restoreAnyway}
        </button>
      ) : undoable ? (
        <span className="end swap">
          <StatusText status={item.status} text={status} />
          <button
            className="mini"
            disabled={undoingTweak !== null}
            aria-label={en.report.undoItem(title)}
            title={en.report.undoItem(title)}
            onClick={() => void undoTweak(run.id, item.tweak, false)}
          >
            {undoingTweak === item.tweak ? en.report.undoing : en.report.undo}
          </button>
        </span>
      ) : (
        <StatusText status={undone || bucket === "superseded" ? "pending" : drifted ? "reverted" : item.status} text={status} />
      )}
      <span className="b">
        {item.error && <span className="mono">{item.error.message}</span>}
        {body}
        {tamper && (
          <>
            {" "}
            {en.report.tamperReminder}{" "}
            <button className="link" onClick={() => void openExternal({ target: "windows_security" })}>
              {en.inspect.openSecurity}
            </button>
          </>
        )}
      </span>
    </li>
  );
}

/**
 * 07 §5.7, 07b §10.2, Tasks 10–12:
 * Issues, waiting items, restore point and undo come before long lists;
 * historical date stays separate from post-run status (undone/drifted/superseded).
 */
export function Report({ report, context }: Props) {
  const askUndo = useFlow((s) => s.askUndo);
  const undoTweak = useFlow((s) => s.undoTweak);
  const undoingTweak = useFlow((s) => s.undoingTweak);
  const scanThisPc = useFlow((s) => s.scanThisPc);
  const backToStart = useFlow((s) => s.backToStart);
  const openTab = useFlow((s) => s.openTab);
  const closeHistoryRun = useFlow((s) => s.closeHistoryRun);
  const catalog = useFlow((s) => s.catalog);
  const issuesRef = useRef<HTMLDivElement>(null);

  const run = report.run;
  const date = longDate(run.started_at);
  const sum = reportSummary(report);
  const count = (test: (i: RunItem_Serialize) => boolean) => run.items.filter(test).length;
  const failed = count((i) => i.status === "failed");
  const notEffective = count((i) => i.status === "not_effective");
  const notRestored = count((i) => i.status === "failed_not_restored");
  const pending = count((i) => PENDING.includes(i.status as string));
  const cancelled = count((i) => i.status === "cancelled");
  const skipped = count((i) => typeof i.status === "object");
  const reverted = run.items.filter((i) => i.status === "reverted");
  const drifted = run.items.filter((i) => driftedAs(run, i) && !undoneAs(run, i));

  const sentences = [
    headline(run.items, date),
    failed > 0 ? en.report.failed(failed) : null,
    notEffective > 0 ? en.report.notEffective(notEffective) : null,
    pending > 0 ? en.report.pending(pending) : null,
    cancelled > 0 ? en.report.cancelled(cancelled) : null,
    skipped > 0 ? en.report.skipped(skipped) : null,
    sum.drifted > 0 ? en.report.drifted(sum.drifted) : null,
    sum.superseded > 0 ? en.report.superseded(sum.superseded) : null,
    sum.undone > 0 ? en.report.undone(sum.undone) : null,
    sum.hasPostRunChanges && sum.tracked > 0 ? en.report.stillTracked(sum.tracked) : null,
  ].filter(Boolean);

  const facts: Fact[] = [
    ...(sum.problems > 0 ? [{ text: en.report.factAttention(sum.problems), color: "red" as const }] : []),
    ...(sum.waiting > 0 ? [{ text: en.report.factWaiting(sum.waiting) }] : []),
    {
      text: sum.hasPostRunChanges ? en.report.factTracked(sum.tracked) : en.report.factVerified(sum.tracked),
      color: sum.tracked > 0 ? ("ok" as const) : undefined,
    },
    ...(sum.undone > 0 ? [{ text: en.report.factUndone(sum.undone) }] : []),
    ...(sum.superseded > 0 ? [{ text: en.report.factSuperseded(sum.superseded) }] : []),
    ...(sum.targets !== sum.total ? [{ text: en.plans.targetsCount(sum.targets) }] : []),
  ].slice(0, 3);

  const documented = run.items.some((i) => i.status === "applied" && catalog[i.tweak]?.effect === "documented");
  const restore = restoreLine(run.restore_point, run.items.length > 0);
  const buildGroups = (buckets: Bucket[]) =>
    buckets
      .flatMap((bucket): { key: string; title: string; items: RunItem_Serialize[] }[] => {
        const items = run.items.filter((i) => bucketOf(run, i, report.owned) === bucket && i.status !== "reverted");
        if (bucket !== "applied") return [{ key: bucket, title: en.report.groups[bucket], items }];
        return [
          {
            key: "applied",
            title: en.report.groups.applied,
            items: items.filter((i) => catalog[i.tweak]?.group !== "comfort" && catalog[i.tweak]?.group !== "privacy"),
          },
          { key: "privacy", title: en.report.groups.privacy, items: items.filter((i) => catalog[i.tweak]?.group === "privacy") },
          { key: "comfort", title: en.report.groups.comfort, items: items.filter((i) => catalog[i.tweak]?.group === "comfort") },
        ];
      })
      .filter((g) => g.items.length > 0);

  const priorityGroups = buildGroups(PRIORITY_BUCKETS);
  const detailGroups = buildGroups(DETAIL_BUCKETS);
  const hasIssues = sum.problems > 0 || notRestored > 0 || run.state === "interrupted" || Boolean(restore?.warn);
  const jumpToIssues = () => {
    issuesRef.current?.scrollIntoView({ behavior: "smooth", block: "start" });
    issuesRef.current?.focus();
  };

  return (
    <>
      <Under>
        <Facts facts={facts} />
        <div className="acts">
          {report.owned.undoable.length > 0 && (
            <button className="btn glass lg" onClick={() => void askUndo(run.id)}>
              {en.report.undoRun}
            </button>
          )}
          {hasIssues ? (
            <button className="cta" onClick={jumpToIssues}>
              {en.report.viewIssues} <Arrow />
            </button>
          ) : context === "history" ? (
            <button className="btn glass lg" onClick={closeHistoryRun}>
              {en.report.backToHistory}
            </button>
          ) : (
            <button className="cta" onClick={() => void backToStart()}>
              {en.report.done}
            </button>
          )}
        </div>
        {(hasIssues || context === "run") && (
          <div className="links">
            {hasIssues &&
              (context === "history" ? (
            <button className="link" onClick={closeHistoryRun}>
              {en.report.backToHistory}
            </button>
          ) : (
            <button className="link" onClick={() => void backToStart()}>
              {en.report.done}
            </button>
          ))}
            {context === "run" && (
              <button className="link" onClick={() => void scanThisPc()}>
                {en.report.scanAgain}
              </button>
            )}
          </div>
        )}
      </Under>
      <Sheet title={en.report.when(planName(run.plan), date)} sub={sentences.join(" ")}>
        <div className="list">
          <div ref={issuesRef} id="report-issues" tabIndex={-1} className="issues-anchor">
            {run.state === "interrupted" && (
              <div className="flag info">
                <b>{en.report.interrupted}</b>
                <span>{en.report.interruptedBody}</span>
              </div>
            )}
            {notRestored > 0 && (
              <div className="flag" role="alert">
                <b>{en.report.failedNotRestored(notRestored)}</b>
                <span>{en.report.failedNotRestoredBody}</span>
              </div>
            )}
            {reverted.map((item) => (
              <div className="flag" key={item.tweak}>
                <b>{en.report.revertedFlag(tweakTitle(item.tweak))}</b>
                <span>{en.report.revertedFlagBody}</span>
              </div>
            ))}
            {drifted.map((item) => (
              <div className="flag" key={`drift-${item.tweak}`}>
                <b>{en.report.driftedFlag(tweakTitle(item.tweak))}</b>
                <span>{en.report.driftedFlagBody}</span>
                {report.owned.undoable.includes(item.tweak) && (
                  <button
                    className="link"
                    disabled={undoingTweak !== null}
                    onClick={() => void undoTweak(run.id, item.tweak, true)}
                  >
                    {en.undo.restoreAnyway}
                  </button>
                )}
              </div>
            ))}
            {restore && (
              <p className={restore.warn ? "flag info num" : "note num"}>
                <span>{restore.text}</span>
              </p>
            )}
            {context === "history" && <p className="note num">{en.report.historyLogNote(date)}</p>}
            {priorityGroups.map((group) => (
              <section key={group.key}>
                <Group title={group.title} note={group.items.length} />
                <ul>
                  {group.items.map((item) => (
                    <ItemRow key={item.tweak} report={report} item={item} />
                  ))}
                </ul>
              </section>
            ))}
          </div>
          <Measured report={report} />
          {documented && <p className="note">{en.report.documentedNote}</p>}
          {detailGroups.map((group) => (
            <section key={group.key}>
              <Group title={group.title} note={group.items.length} />
              <ul>
                {group.items.map((item) => (
                  <ItemRow key={item.tweak} report={report} item={item} />
                ))}
              </ul>
              {group.key === "undone" && group.items.some((i) => !catalog[i.tweak]?.retired) && (
                <p className="note">
                  {en.report.undoneExcludedNote}
                  <button className="link" onClick={() => void openTab("settings")}>
                    {en.report.openSettings}
                  </button>
                </p>
              )}
            </section>
          ))}
        </div>
      </Sheet>
    </>
  );
}
