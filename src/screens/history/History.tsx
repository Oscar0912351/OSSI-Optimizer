import type { CleanupRecord_Serialize, History_Serialize, RunSummary_Serialize } from "../../shared/bindings";
import { appSize, longDate, planName } from "../../shared/format";
import { en } from "../../shared/i18n/en";
import type { Seg } from "../../shared/ui/Dial";
import { Chevron } from "../../shared/ui/icons";
import { Dot, ErrorFlag, Facts, Group, Loading, Sheet, Under, type Fact } from "../../shared/ui/parts";
import { useFlow } from "../../app/store";
import { Report } from "../report/Report";
import { freed } from "../cleanup/Cleanup";

function needsAttention(run: RunSummary_Serialize): boolean {
  return run.state === "interrupted" || run.state === "pending_reboot" || run.failed > 0 || run.reverted > 0;
}

function stateText(run: RunSummary_Serialize, history: History_Serialize): string {
  const owned = history.owned[run.id];
  if (run.undone > 0 && !owned) return en.history.states.undone;
  return en.history.states[run.state];
}

function stateColor(run: RunSummary_Serialize, history: History_Serialize): Seg {
  if (run.undone > 0 && !history.owned[run.id]) return "dim";
  if (run.state === "interrupted" || run.failed > 0 || run.reverted > 0) return "red";
  return run.state === "completed" ? "ok" : "wait";
}

/** A cleanup or drive optimization has no undo; its row says what it did (16 F6). */
function CleanupRow({ record }: { record: CleanupRecord_Serialize }) {
  const h = en.history;
  const outcome = record.optimize
    ? record.optimize.outcome.outcome
    : record.items.some((i) => i.outcome.outcome === "failed")
      ? "failed"
      : record.items.some((i) => i.outcome.outcome === "cancelled")
        ? "cancelled"
        : "done";
  const gained = freed(record);
  const name = record.optimize
    ? outcome === "done"
      ? h.optimizeName(h.actions[record.optimize.action])
      : h.optimizeFailed
    : h.cleanupName;
  return (
    <li className="row">
      <Dot color={outcome === "done" ? "ok" : outcome === "failed" ? "red" : "dim"} />
      <span className="t">{name}</span>
      <span className="tag num">{record.optimize ? h.noUndo : h.cleanupTag(record.items.length, gained !== null && gained > 0 ? appSize(gained) : null)}</span>
      <span className="end st">{h.cleanupStates[outcome]}</span>
      <span className="b num">{longDate(record.started_at)}</span>
    </li>
  );
}

/** 07 §5.8, 07b D13: every run, newest first. The dial shows what Undo all can restore. */
export function History() {
  const history = useFlow((s) => s.history);
  const loadHistory = useFlow((s) => s.loadHistory);
  const openHistoryRun = useFlow((s) => s.openHistoryRun);
  const closeHistoryRun = useFlow((s) => s.closeHistoryRun);
  const askUndo = useFlow((s) => s.askUndo);
  const openTab = useFlow((s) => s.openTab);
  const open = history.open;

  if (open) {
    if (open.report) return <Report report={open.report} context="history" />;
    return (
      <Sheet title={en.history.title} busy={!open.error}>
        {open.error ? (
          <div className="list">
            <ErrorFlag
              error={open.error}
              action={
                <button className="link" onClick={closeHistoryRun}>
                  {en.report.backToHistory}
                </button>
              }
            />
          </div>
        ) : (
          <Loading label={en.report.loading} />
        )}
      </Sheet>
    );
  }

  const data = history.data;
  const cleanups = data?.cleanups ?? [];
  if (history.error || !data) {
    return (
      <Sheet title={en.history.title} busy={!history.error}>
        {history.error ? (
          <div className="list">
            <ErrorFlag
              error={history.error}
              action={
                <button className="link" onClick={() => void loadHistory()}>
                  {en.common.retry}
                </button>
              }
            />
          </div>
        ) : (
          <Loading label={en.history.loading} />
        )}
      </Sheet>
    );
  }

  if (data.runs.length === 0 && cleanups.length === 0) {
    return (
      <Under main>
        <button className="btn glass" onClick={() => void openTab("optimize")}>
          {en.history.goToOptimize}
        </button>
      </Under>
    );
  }

  const owned = Object.values(data.owned).filter((o) => o !== undefined);
  const undoable = owned.reduce((n, o) => n + o.undoable.length, 0);
  const irreversible = owned.reduce((n, o) => n + o.irreversible.length, 0);
  const attentionRuns = data.runs.filter(needsAttention);
  const facts: Fact[] = [
    { text: en.history.runs(data.runs.length) },
    ...(undoable + irreversible > 0 ? [{ text: en.history.inPlace(undoable + irreversible), color: "ok" as const }] : []),
    ...(irreversible > 0 ? [{ text: en.plans.cannotUndoCount(irreversible), color: "red" as const }] : []),
  ];
  return (
    <>
      <Under>
        <Facts facts={facts} />
        <div className="acts">
          <button className="btn glass lg num" disabled={undoable === 0} onClick={() => void askUndo(null)}>
            {undoable > 0 ? en.history.undoAllCount(undoable) : en.history.undoAll}
          </button>
        </div>
      </Under>
      <Sheet title={en.history.title} sub={undoable + irreversible > 0 ? en.history.note(undoable, irreversible) : undefined}>
        <div className="list">
          {attentionRuns.length > 0 && (
            <div className="flag info">
              <b>{en.history.attentionBanner(attentionRuns.length)}</b>
              <button className="link" onClick={() => void openHistoryRun(attentionRuns[0]!.id)}>
                {en.history.openLatestIssue}
              </button>
            </div>
          )}
          <ul>
            {data.runs.map((run) => (
              <li className="row" key={run.id}>
                <Dot color={stateColor(run, data)} />
                <button className="t" aria-label={en.history.open(planName(run.plan), longDate(run.started_at))} onClick={() => void openHistoryRun(run.id)}>
                  {planName(run.plan)}
                </button>
                <span className="tag num">{en.history.applied(run.applied, run.reverted, run.undone, run.pending, run.failed)}</span>
                <span className="end pass st">
                  {stateText(run, data)} <Chevron />
                </span>
                <span className="b num">{longDate(run.started_at)}</span>
              </li>
            ))}
          </ul>
          {cleanups.length > 0 && (
            <>
              <Group title={en.history.cleanups} note={cleanups.length} />
              <ul>
                {cleanups.map((record) => (
                  <CleanupRow key={record.id} record={record} />
                ))}
              </ul>
            </>
          )}
        </div>
        <div className="sf">{en.history.stored}</div>
      </Sheet>
    </>
  );
}
