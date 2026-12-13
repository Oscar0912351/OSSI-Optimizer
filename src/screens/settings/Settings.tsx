import type { PlanKind } from "../../shared/bindings";
import { en, tweakTitle } from "../../shared/i18n/en";
import { Avatar, NoAvatar } from "../../shared/ui/Avatar";
import { ErrorFlag, Group, Loading, Segmented, Sheet, Switch } from "../../shared/ui/parts";
import { updateBlocked, useFlow } from "../../app/store";

const t = en.settings;

const PLANS: { value: PlanKind; label: string }[] = [
  { value: "optimized", label: en.plans.optimized },
  { value: "all_in", label: en.plans.allIn },
];

/** A deselection is a tweak, or one startup app as `<tweak>/<entry>` (B27). */
function excludedTitle(id: string): string {
  const [tweak = id, ...entry] = id.split("/");
  return entry.length > 0 ? `${tweakTitle(tweak)} · ${entry.join("/")}` : tweakTitle(tweak);
}

function AccountRows() {
  const account = useFlow((s) => s.account);
  const openAccount = useFlow((s) => s.openAccount);
  const cancelSignIn = useFlow((s) => s.cancelSignIn);
  const signOut = useFlow((s) => s.signOut);
  const openExternal = useFlow((s) => s.openExternal);

  switch (account.state) {
    case "guest":
      return (
        <div className="row me">
          <NoAvatar size="md" />
          <span className="t">{t.guest}</span>
          <span className="b">{t.guestBody}</span>
          <button className="mini end" onClick={openAccount}>
            {en.account.signIn}
          </button>
        </div>
      );
    case "signing_in":
      return (
        <div className="row me">
          <NoAvatar size="md" busy />
          <span className="t" role="status">
            {en.account.signingIn}
          </span>
          <span className="b">{en.account.signingInBody}</span>
          <button className="mini end" onClick={() => void cancelSignIn()}>
            {en.account.cancel}
          </button>
        </div>
      );
    case "signed_in":
      return (
        <>
          <div className="row me">
            <Avatar account={account} size="md" />
            <span className="t">{account.display_name || `@${account.handle}`}</span>
            <span className="b">
              {account.display_name ? `@${account.handle} · ` : ""}
              {account.offline ? en.account.offline : en.account.signedInWith}
            </span>
            <button className="mini end" onClick={() => void signOut()}>
              {en.account.signOut}
            </button>
          </div>
          <div className="row">
            <span className="t">{t.manage}</span>
            <span className="b">{t.manageBody}</span>
            <button className="mini end" onClick={() => void openExternal({ target: "account" })}>
              {t.open}
            </button>
          </div>
        </>
      );
    case "unavailable":
      return (
        <div className="row me q">
          <NoAvatar size="md" />
          <span className="t">{en.account.unavailable}</span>
          <span className="b">{en.account.unavailableHint}</span>
        </div>
      );
  }
}

function formatChecked(unix: number): string {
  return new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }).format(
    new Date(unix * 1000),
  );
}

/** Keep update actions together, outside the window controls. */
function UpdateRows() {
  const update = useFlow((s) => s.update);
  const updatePct = useFlow((s) => s.updatePct);
  const updateBusy = useFlow((s) => s.updateBusy);
  const checkUpdate = useFlow((s) => s.checkUpdate);
  const installUpdate = useFlow((s) => s.installUpdate);
  const setNotesOpen = useFlow((s) => s.setUpdateNotesOpen);
  const blocked = useFlow((s) => updateBlocked(s.screen));
  const issue = useFlow((s) => s.updateIssue);
  const installed = useFlow((s) => s.whatsNew);

  if (!update && !issue) return <Loading label={t.loading} />;

  if (update?.state === "dev") {
    return (
      <div className="row one q">
        <span className="t">{en.update.devBuild}</span>
      </div>
    );
  }

  const u = en.update;
  const state = update?.state;
  const checking = state === "checking" || (updateBusy === "check" && state !== "downloading" && state !== "available");
  const installing = state === "installing" || updateBusy === "install";
  const downloading = state === "downloading" || state === "available";
  const ready = state === "ready";
  const status = () => {
    if (installing) return u.installing;
    if (checking) return t.checking;
    if (downloading) return updatePct == null ? u.downloading : `${u.downloading} ${updatePct}%`;
    if (ready && blocked) return u.busyBody;
    if (issue && state !== "failed") return issue;
    if (ready) return u.restartTitle;
    if (state === "no_release") return u.noRelease;
    if (state === "up_to_date") return u.upToDate;
    if (state !== "failed") return u.neverChecked;
    switch (update?.error?.reason) {
      case "network": return u.network;
      case "integrity": return u.integrityFailed;
      case "not_genuine": return u.notGenuine;
      case "local": return u.local;
      case "manifest": return u.manifest;
      default: return u.failedBody;
    }
  };
  return (
    <>
      <div className="row update-row">
        <span className="t">
          {ready && !installing && update?.latest ? `${u.ready} · ${formatChecked(update.latest.build_id)}` : t.updates}
        </span>
        <div className="b" role="status">
          {status()}
          {!issue && !checking && (state === "up_to_date" || state === "no_release") && update?.checked_at
            ? ` · ${u.lastChecked} ${formatChecked(update.checked_at)}` : null}
          {downloading && updatePct !== null && (
            <div className="bar-track" role="progressbar" aria-label={u.downloading} aria-valuenow={updatePct}>
              <span style={{ transform: `scaleX(${updatePct / 100})` }} />
            </div>
          )}
        </div>
        <div className="end row-end">
          {!!update?.pending.length && (ready || downloading) && !installing && (
            <button className="mini" onClick={() => setNotesOpen("pending")}>{u.notes}</button>
          )}
          {ready && !installing ? (
            <button className="mini go" disabled={blocked || updateBusy !== null} onClick={() => void installUpdate()}>
              {u.restart}
            </button>
          ) : !downloading && !installing && (
            <button className="mini" disabled={checking} onClick={() => void checkUpdate()}>
              {issue || state === "failed" ? en.common.retry : t.checkNow}
            </button>
          )}
        </div>
      </div>
      {installed && (
        <div className="row one">
          <span className="t">{en.whatsNew.installedTitle}</span>
          <button className="mini end" onClick={() => setNotesOpen("installed")}>{u.notes}</button>
        </div>
      )}
    </>
  );
}

function Deselected() {
  const excluded = useFlow((s) => s.excluded);
  const loadExcluded = useFlow((s) => s.loadExcluded);
  const includeAgain = useFlow((s) => s.includeAgain);
  const ids = excluded.ids;

  return (
    <>
      <Group title={t.deselected} note={ids && ids.length > 0 ? ids.length : undefined} />
      {excluded.error && (
        <ErrorFlag
          error={excluded.error}
          action={
            <button className="link" onClick={() => void loadExcluded()}>
              {en.common.retry}
            </button>
          }
        />
      )}
      {!ids && !excluded.error && <Loading label={t.loading} />}
      {ids?.length === 0 && (
        <div className="row one q">
          <span className="t">{t.deselectedEmpty}</span>
        </div>
      )}
      {ids?.map((id) => (
        <div className="row one" key={id}>
          <span className="t">{excludedTitle(id)}</span>
          <button className="mini end" disabled={excluded.saving} onClick={() => void includeAgain([id])}>
            {t.include}
          </button>
        </div>
      ))}
      {ids && ids.length > 1 && (
        <div className="row one all">
          <button className="link end" disabled={excluded.saving} onClick={() => void includeAgain(ids)}>
            {t.includeAll}
          </button>
        </div>
      )}
    </>
  );
}

/**
 * Plan 11 §3 (B48, B54): the few choices the app remembers, on one sheet
 * without the dial. Only what works today is here; every row acts at once and
 * is saved on this PC.
 */
export function Settings() {
  const prefs = useFlow((s) => s.prefs);
  const setPrefs = useFlow((s) => s.setPrefs);
  const version = useFlow((s) => s.version);
  const update = useFlow((s) => s.update);
  const changes = useFlow((s) => Object.keys(s.catalog).length);
  const openExternal = useFlow((s) => s.openExternal);

  return (
    <Sheet title={t.title} sub={t.sub}>
      <div className="list plain">
        <UpdateRows />
        <Group title={t.account} />
        <AccountRows />

        <Group title={t.scan} />
        <div className="row">
          <span className="t" id="set-measure">
            {t.measure}
          </span>
          <span className="b">{t.measureBody}</span>
          <Switch on={prefs.measure} labelledBy="set-measure" onChange={(measure) => void setPrefs({ measure })} />
        </div>
        <div className="row">
          <span className="t">{t.firstPlan}</span>
          <span className="b">{t.firstPlanBody}</span>
          <div className="end">
            <Segmented small label={t.firstPlan} value={prefs.first_plan} options={PLANS} onChange={(first_plan) => void setPrefs({ first_plan })} />
          </div>
        </div>

        <Deselected />

        <Group title={t.about} />
        <div className="row one">
          <span className="t">{t.version}</span>
          <span className="tag num end">
            {version ?? en.common.dash}
            {update?.build_id != null && <span className="build"> {formatChecked(update.build_id)}</span>}
          </span>
        </div>
        <div className="row one">
          <span className="t">{t.catalogue}</span>
          <span className="tag num end">{changes > 0 ? t.changes(changes) : en.common.dash}</span>
        </div>
        <div className="row">
          <span className="t">{t.source}</span>
          <span className="b">{t.sourceBody}</span>
          <button className="mini end" onClick={() => void openExternal({ target: "repository" })}>
            {t.open}
          </button>
        </div>
        <div className="row one">
          <span className="t">{t.terms}</span>
          <button className="mini end" onClick={() => void openExternal({ target: "terms" })}>
            {t.open}
          </button>
        </div>
        <div className="row one">
          <span className="t">{t.privacy}</span>
          <button className="mini end" onClick={() => void openExternal({ target: "privacy" })}>
            {t.open}
          </button>
        </div>
      </div>
    </Sheet>
  );
}
