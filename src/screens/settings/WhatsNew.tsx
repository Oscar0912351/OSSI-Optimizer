import type { ChangeKind, ReleaseEntry_Serialize } from "../../shared/bindings";
import { en } from "../../shared/i18n/en";
import { Modal } from "../../shared/ui/Overlay";
import { useFlow } from "../../app/store";

const KIND_ORDER: ChangeKind[] = ["new", "improved", "fixed"];
const KIND_LABEL: Record<ChangeKind, string> = {
  new: en.whatsNew.kindNew,
  improved: en.whatsNew.kindImproved,
  fixed: en.whatsNew.kindFixed,
};

function buildDate(buildId: number): string {
  return new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "long" }).format(new Date(buildId * 1000));
}

/** The notes, newest build first, grouped by kind. They come unsigned in
    the manifest, so they are only ever shown as plain text. */
function Notes({ releases }: { releases: ReleaseEntry_Serialize[] }) {
  return (
    <div className="scroll notes">
      {releases.map((release) => (
        <section key={release.build_id} className="note">
          {releases.length > 1 && (
            <h3>
              <span>{buildDate(release.build_id)}</span>
              <span className="tag num">v{release.version}</span>
            </h3>
          )}
          {KIND_ORDER.map((kind) => {
            const changes = release.changes.filter((change) => change.kind === kind);
            if (changes.length === 0) return null;
            return (
              <div key={kind} className="kind">
                <b data-kind={kind}>{KIND_LABEL[kind]}</b>
                <ul>
                  {changes.map((change, index) => (
                    <li key={index}>{change.text}</li>
                  ))}
                </ul>
              </div>
            );
          })}
        </section>
      ))}
    </div>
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
      <p>{installed ? en.whatsNew.installedBody : en.whatsNew.pendingBody}</p>
      <Notes releases={releases} />
      <div className="acts">
        <button className="cta sm" autoFocus onClick={close}>{en.whatsNew.done}</button>
      </div>
    </Modal>
  );
}
