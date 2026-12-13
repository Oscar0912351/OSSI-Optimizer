import { longDate, planName } from "../../shared/format";
import { en } from "../../shared/i18n/en";
import { Arrow } from "../../shared/ui/icons";
import { Under, errorText } from "../../shared/ui/parts";
import { useFlow, type Screen } from "../../app/store";

type Props = { screen: Extract<Screen, { name: "after" }> };

/**
 * 06 §4.2, §4.3: the wait before the after measurement, then the same still
 * screen as before (07 §4). If the after measurement fails, changes are
 * already applied: offer retry or open the report without re-applying.
 */
export function After({ screen }: Props) {
  const skipMeasurement = useFlow((s) => s.skipMeasurement);
  const retryAfterMeasurement = useFlow((s) => s.retryAfterMeasurement);
  const openAfterReport = useFlow((s) => s.openAfterReport);

  if (screen.issue) {
    return (
      <Under main alert>
        <p className="hint wide">{en.after.failedBody}</p>
        <p className="mono">{errorText(screen.issue.error)}</p>
        <div className="acts">
          <button className="btn glass md" onClick={() => void retryAfterMeasurement()}>
            {en.after.retry}
          </button>
          <button className="cta sm" onClick={() => void openAfterReport()}>
            {en.after.viewReport} <Arrow />
          </button>
        </div>
        <p className="last num">{en.report.when(planName(screen.run.plan), longDate(screen.run.started_at))}</p>
      </Under>
    );
  }

  const settling = screen.progress === null || screen.progress.step === "settling";
  const afterRestart = screen.run.confirmed_at !== null;
  const body = !settling ? en.after.body : afterRestart ? en.after.startupBody : en.after.settlingBody;
  return (
    <Under main>
      <p className="hint wide">{body}</p>
      <button className="btn glass" onClick={() => void skipMeasurement()}>
        {settling && afterRestart ? en.after.withoutWaiting : en.after.skip}
      </button>
      <p className="last num">{en.report.when(planName(screen.run.plan), longDate(screen.run.started_at))}</p>
    </Under>
  );
}
