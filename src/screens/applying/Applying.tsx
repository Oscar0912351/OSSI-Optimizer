import { useEffect, useRef } from "react";
import type { ItemStatus } from "../../shared/bindings";
import { planName } from "../../shared/format";
import { en, tweakTitle } from "../../shared/i18n/en";
import { Dot, Facts, Group, Sheet, Under, type Fact } from "../../shared/ui/parts";
import { statusSeg } from "../../app/dial";
import { useFlow, type Screen } from "../../app/store";
import { StatusText } from "../report/StatusText";

type Props = { screen: Extract<Screen, { name: "applying" }> };

/** 07 §5.5: the live list from `apply://progress`, in the order the engine applies. */
export function Applying({ screen }: Props) {
  const stopApply = useFlow((s) => s.stopApply);
  const items = screen.run?.items ?? [];
  const status = (tweak: string): ItemStatus => screen.statuses[tweak] ?? "pending";
  const started = items.some((i) => status(i.tweak) !== "pending");
  const writing = items.find((i) => status(i.tweak) === "writing");
  const phases = [...new Set(items.map((i) => i.phase))].sort() as (1 | 2 | 3)[];
  const now = useRef<HTMLLIElement>(null);

  const verified = items.filter((i) => status(i.tweak) === "applied").length;
  const waiting = items.filter((i) => {
    const s = status(i.tweak);
    return s === "pending_reboot" || s === "pending_sign_out" || s === "in_progress";
  }).length;
  const failed = items.filter((i) => {
    const s = status(i.tweak);
    return s === "failed" || s === "failed_not_restored";
  }).length;
  const facts: Fact[] = [
    ...(verified > 0 ? [{ text: en.applying.factVerified(verified), color: "ok" as const }] : []),
    ...(waiting > 0 ? [{ text: en.applying.factWaiting(waiting) }] : []),
    ...(failed > 0 ? [{ text: en.applying.factFailed(failed), color: "red" as const }] : []),
  ];

  // The change being written stays in view.
  useEffect(() => {
    now.current?.scrollIntoView({ block: "nearest" });
  }, [writing?.tweak]);

  return (
    <>
      <Under>
        <Facts facts={facts} />
        <p className="hint">{en.applying.sub}</p>
        {screen.stopping ? (
          <p className="hint" role="status">
            {en.applying.stopping}
          </p>
        ) : (
          <button className="btn glass" onClick={() => void stopApply()}>
            {en.applying.stop}
          </button>
        )}
      </Under>
      <Sheet title={en.applying.title(planName(screen.kind))} sub={!started ? en.applying.starting : en.applying.phases[(writing?.phase ?? phases[phases.length - 1] ?? 1) as 1 | 2 | 3]} busy>
        <div className="list" aria-live="polite">
          {phases.map((phase) => {
            const own = items.filter((i) => i.phase === phase);
            return (
              <section key={phase}>
                <Group title={en.applying.phases[phase]} note={own.length} />
                <ul>
                  {own.map((item) => {
                    const s = status(item.tweak);
                    return (
                      <li key={item.tweak} ref={item === writing ? now : undefined} className={`row${s === "pending" ? " q" : ""}`}>
                        <Dot color={statusSeg(s)} />
                        <span className="t">{tweakTitle(item.tweak)}</span>
                        <StatusText status={s} />
                        <span className="b">{en.tweaks[item.tweak]?.body}</span>
                      </li>
                    );
                  })}
                </ul>
              </section>
            );
          })}
        </div>
        <div className="sf">{en.applying.stopNote}</div>
      </Sheet>
    </>
  );
}
