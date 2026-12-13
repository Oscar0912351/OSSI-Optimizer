import { en } from "../../shared/i18n/en";
import { Arrow } from "../../shared/ui/icons";
import { Under, errorText } from "../../shared/ui/parts";
import { useFlow, type Screen } from "../../app/store";

type Props = { screen: Extract<Screen, { name: "measuring" }> };

/**
 * E3 / 07 §5.3: optional 30-second idle baseline before applying.
 * Completely still while sampling; on cancel, disturbance or error, explains
 * what happened and lets the user retry, apply without measurement, or go back.
 */
export function Measuring({ screen }: Props) {
  const skipMeasurement = useFlow((s) => s.skipMeasurement);
  const retryBeforeMeasurement = useFlow((s) => s.retryBeforeMeasurement);
  const applyWithoutMeasurement = useFlow((s) => s.applyWithoutMeasurement);
  const backToPlanFromMeasurement = useFlow((s) => s.backToPlanFromMeasurement);

  if (!screen.issue) {
    return (
      <Under main>
        <p className="hint wide">{en.measure.hint}</p>
        <button className="btn glass" onClick={() => void skipMeasurement()}>
          {en.measure.skip}
        </button>
      </Under>
    );
  }

  const body =
    screen.issue.kind === "cancelled"
      ? en.measure.cancelledBody
      : screen.issue.kind === "disturbed"
        ? en.measure.disturbedBody(screen.issue.discarded, screen.issue.total)
        : en.measure.failedBody;

  return (
    <Under main alert={screen.issue.kind === "failed"}>
      <p className="hint wide">{body}</p>
      {screen.issue.kind === "failed" && <p className="mono">{errorText(screen.issue.error)}</p>}
      <div className="acts">
        <button className="btn glass md" onClick={() => void retryBeforeMeasurement()}>
          {en.measure.retry}
        </button>
        <button className="cta sm" onClick={() => void applyWithoutMeasurement()}>
          {en.measure.applyWithout} <Arrow />
        </button>
      </div>
      <button className="link back-link" onClick={backToPlanFromMeasurement}>
        {en.measure.backToPlan}
      </button>
    </Under>
  );
}
