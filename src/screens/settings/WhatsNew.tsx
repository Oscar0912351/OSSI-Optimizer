import { useState } from "react";
import type { ChangeKind, ReleaseEntry_Serialize } from "../../shared/bindings";
import { en } from "../../shared/i18n/en";
import { Dial } from "../../shared/ui/Dial";
import { Mark } from "../../shared/ui/icons";
import { Segmented } from "../../shared/ui/parts";
import { Modal } from "../../shared/ui/Overlay";
import { useFlow } from "../../app/store";

const KIND_ORDER: ChangeKind[] = ["new", "improved", "fixed"];
const KIND_LABEL: Record<ChangeKind, string> = {
  new: en.whatsNew.kindNew,
  improved: en.whatsNew.kindImproved,
  fixed: en.whatsNew.kindFixed,
};

const buildDate = new Intl.DateTimeFormat("en-GB", {
  day: "numeric", month: "short", hour: "2-digit", minute: "2-digit",
});

const sentences = new Intl.Segmenter("en", { granularity: "sentence" });

function NoteText({ text }: { text: string }) {
  const lead = sentences.segment(text).containing(0)?.segment ?? "";
  return <li><strong>{lead}</strong>{text.slice(lead.length)}</li>;
}

function KindIcon({ kind }: { kind: ChangeKind }) {
  const paths = {
    new: "M10 3v14M3 10h14",
    improved: "M4 13l6-6 6 6M4 8l6-6 6 6",
    fixed: "M3 10l5 5 9-10",
  };
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <path d={paths[kind]} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

/** Newest build first. Unsigned manifest text is rendered as plain text only. */
function Notes({ releases, installed }: { releases: ReleaseEntry_Serialize[]; installed: boolean }) {
  const [selected, setSelected] = useState<ChangeKind | "all">("all");
  const counts = { new: 0, improved: 0, fixed: 0, all: 0 };
  for (const release of releases) {
    for (const change of release.changes) {
      counts[change.kind]++;
      counts.all++;
    }
  }
  const kinds = KIND_ORDER.filter((kind) => counts[kind] > 0);
  const filter = counts[selected] ? selected : "all";
  const options = [
    { value: "all" as const, label: `${en.whatsNew.all} · ${counts.all}` },
    ...kinds.map((kind) => ({ value: kind, label: `${KIND_LABEL[kind]} · ${counts[kind]}` })),
  ];
  const count = counts[filter];
  const unit = en.whatsNew.count(count);
  const latest = releases[0];
  const tone = installed ? "ok" : "ember";

  return (
    <>
      <div className="notes-brand">
        <Mark />{en.app.name}
        {latest && <span>v{latest.version}</span>}
      </div>
      <p>{installed ? en.whatsNew.installedBody : en.whatsNew.pendingBody}</p>
      <div className="notes-meter" data-tone={tone} aria-live="polite">
        <Dial model={{
          layout: "center",
          tone,
          ticks: { total: 60, lit: 0 },
          full: count === 1 ? tone : undefined,
          segs: count > 1 ? Array.from({ length: count }, () => tone) : [],
          center: { kind: "count", value: String(count), unit },
          label: `${count} ${unit}`,
        }} />
      </div>
      {kinds.length > 1 && (
        <Segmented small label={en.whatsNew.filter} value={filter} options={options} onChange={setSelected} />
      )}
      <div key={filter} className="scroll notes" role="region" aria-label={en.whatsNew.title} tabIndex={0}>
        {releases.map((release) => {
          const groups = kinds.filter((kind) =>
            (filter === "all" || kind === filter) && release.changes.some((change) => change.kind === kind),
          );
          return groups.map((kind, index) => (
            <section key={`${release.build_id}-${kind}`}>
              <h3>
                <KindIcon kind={kind} />
                {KIND_LABEL[kind]}
                {index === 0 && (
                  <span className="num">
                    {release.version !== latest?.version && `v${release.version} · `}
                    {buildDate.format(release.build_id * 1000)}
                  </span>
                )}
              </h3>
              <ul>
                {release.changes.map((change, i) =>
                  change.kind === kind && <NoteText key={i} text={change.text} />,
                )}
              </ul>
            </section>
          ));
        })}
      </div>
    </>
  );
}

export function WhatsNewHost() {
  const update = useFlow((s) => s.update);
  const whatsNew = useFlow((s) => s.whatsNew);
  const notesOpen = useFlow((s) => s.updateNotesOpen);
  const setNotesOpen = useFlow((s) => s.setUpdateNotesOpen);
  const dismissWhatsNew = useFlow((s) => s.dismissWhatsNew);

  const installed = notesOpen === "installed";
  const releases = installed ? whatsNew?.releases : update?.pending;
  if (!notesOpen || !releases?.length) return null;
  const close = () => installed ? void dismissWhatsNew() : setNotesOpen(null);
  return (
    <Modal title={en.whatsNew.title} onClose={close}>
      <Notes key={notesOpen} releases={releases} installed={installed} />
      <div className="acts">
        <button className="cta sm" autoFocus onClick={close}>{en.whatsNew.done}</button>
      </div>
    </Modal>
  );
}
