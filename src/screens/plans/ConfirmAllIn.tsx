import type { Cost, PlanItem_Serialize, Plans_Serialize } from "../../shared/bindings";
import { en, tweakTitle } from "../../shared/i18n/en";
import { Arrow } from "../../shared/ui/icons";
import { Modal } from "../../shared/ui/Overlay";
import { Switch } from "../../shared/ui/parts";
import { useFlow } from "../../app/store";
import { finishNote } from "./planText";

const ROWS: { cost: Cost; label: string }[] = [
  { cost: "security", label: en.confirm.lowersSecurity },
  { cost: "feature", label: en.confirm.costsFeatures },
  { cost: "power", label: en.confirm.morePower },
  { cost: "stability", label: en.confirm.lessStable },
];

const names = (items: PlanItem_Serialize[]) => items.map((i) => tweakTitle(i.tweak)).join(", ");

/** One change by name, or a count with the names under it. */
function Named({ items }: { items: PlanItem_Serialize[] }) {
  if (items.length === 1) return <dd>{names(items)}</dd>;
  return (
    <dd className="num">
      {en.confirm.show(items.length)}
      <small>{names(items)}</small>
    </dd>
  );
}

/** 04 §8: one confirmation for All in, never one per tweak. What cannot be undone is always shown. */
export function ConfirmAllIn({ plans, onClose }: { plans: Plans_Serialize; onClose: () => void }) {
  const applyPlan = useFlow((s) => s.applyPlan);
  const measure = useFlow((s) => s.prefs.measure);
  const setPrefs = useFlow((s) => s.setPrefs);
  const busy = useFlow((s) => s.excluded.saving || (s.screen.name === "plan_ready" && (s.screen.saving || s.screen.stale)));
  const plan = plans.all_in;
  const selected = plan.items.filter((i) => i.selected);
  const irreversible = selected.filter((i) => i.costs.includes("irreversible"));
  const onlyApps = irreversible.every((i) => i.tweak.startsWith("apps.remove."));
  const finish = plan.summary.reboot === "required" ? en.confirm.restart : plan.summary.reboot === "sign_out" ? en.confirm.signOut : null;
  const ids = new Set(selected.map((i) => i.tweak));
  return (
    <Modal title={en.confirm.title} wide alert onClose={onClose}>
      <p className="num">{en.confirm.lede(plan.summary.count, plan.summary.changes, finish ?? finishNote(plan))}</p>
      <div className="scroll">
        <dl className="costs">
          {ROWS.map(({ cost, label }) => {
            const items = selected.filter((i) => i.costs.includes(cost) && !i.costs.includes("irreversible"));
            if (items.length === 0) return null;
            return (
              <div key={cost} className="ct">
                <dt>{label}</dt>
                <Named items={items} />
              </div>
            );
          })}
          {irreversible.length > 0 && (
            <>
              <dt className="red">{en.confirm.cannotBeUndone}</dt>
              <dd className="num">
                {onlyApps ? en.plans.appsRemoved(irreversible.length) : en.confirm.show(irreversible.length)}
                <small>
                  {onlyApps ? irreversible.map((i) => tweakTitle(i.tweak).replace(en.plans.removePrefix, "")).join(", ") : names(irreversible)}
                  {onlyApps && `. ${en.report.reinstall}`}
                </small>
              </dd>
            </>
          )}
        </dl>
        {ids.has("security.defender-realtime.off") && <p>{en.confirm.defenderNote}</p>}
        {ids.has("security.bitlocker.off") && <p>{en.confirm.bitlockerNote}</p>}
      </div>
      <div className="measure-opt in-modal">
        <span id="confirm-measure">{en.plans.measureBeforeApply}</span>
        <Switch on={measure} labelledBy="confirm-measure" disabled={busy} onChange={(on) => void setPrefs({ measure: on })} />
      </div>
      <div className="acts">
        <button className="btn glass md" autoFocus onClick={onClose}>
          {en.confirm.cancel}
        </button>
        <button className="cta sm" disabled={busy || plan.summary.count === 0} onClick={() => void applyPlan("all_in", plan.revision)}>
          {en.confirm.apply} <Arrow />
        </button>
      </div>
    </Modal>
  );
}
