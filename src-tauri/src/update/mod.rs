//! Updates (08 §7, B57), built like Open Dock's: `latest.json` from the
//! newest GitHub release, compared by build id. A newer build is downloaded
//! in the background and checked against the embedded key; Settings
//! then offers `Restart to update`, which installs it silently and starts
//! the app again. Never during a task, and never while a run waits.
//!
//! Only release builds made by `scripts/build-release.mjs` carry a build id;
//! every other build is `Dev` and never checks.

mod install;
mod net;
mod notes;
mod verify;

pub use notes::{ReleaseEntry, WhatsNew};

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ossi_engine::store::Store;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use specta::Type;
use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::events::{UpdateProgressEvent, UpdateStatusEvent};
use crate::http::ChunkSink;
use crate::state::AppState;

const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(15);
/// One small manifest request an hour finds a build that came out while the
/// app was open; between them the thread sleeps.
const PERIODIC_CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// While the engine works (a scan, a measurement, an apply), the check waits.
const DEFERRED_CHECK_RETRY: Duration = Duration::from_secs(10 * 60);
/// The thread wakes at least this often and measures the hour on the wall
/// clock, so a PC that slept past it checks soon after it wakes.
const BACKGROUND_TICK: Duration = Duration::from_secs(5 * 60);
/// When the window comes to the front and the last attempt is older than
/// this, the app checks at once, like Open Dock's control center.
const FOCUS_CHECK_MIN_AGE: Duration = Duration::from_secs(10 * 60);
const MANIFEST_LIMIT: usize = 1 << 20;
const MAX_INSTALLER_BYTES: u64 = 200 * 1024 * 1024;
/// Progress events at most this often, in bytes.
const PROGRESS_STEP: u64 = 256 * 1024;
/// A manifest check, including redirects, must finish within this time.
const MANIFEST_DEADLINE: Duration = Duration::from_secs(30);
/// An installer download must finish within this time, however slowly the
/// server trickles bytes; the per-operation WinHTTP timeout is only 10 s.
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(60 * 60);

/// Why a check, a download or an install did not go through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type, thiserror::Error)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum UpdateError {
    /// A build without a build id (`npm run dev:app`, `build:tauri:dir`).
    #[error("updates only work in the installed app")]
    NotInstalled,
    /// GitHub has no release yet.
    #[error("no release has been published yet")]
    NoRelease,
    #[error("GitHub could not be reached: {message}")]
    Network { message: String },
    #[error("the release information is invalid: {message}")]
    Manifest { message: String },
    /// The download does not match the hash in the manifest.
    #[error("the download does not match the release")]
    Integrity,
    /// The signature does not verify against the embedded key.
    #[error("the update could not be verified as genuine")]
    NotGenuine,
    /// A check or download already runs.
    #[error("an update check or download is already running")]
    Working,
    /// A scan, apply, undo or confirmation runs, here or in `ossi-opt`.
    #[error("another task is running")]
    TaskRunning,
    /// A run waits for a restart, a sign-out or Windows, or was interrupted.
    #[error("a run waits to be confirmed")]
    RunWaiting,
    /// A file or process on this PC.
    #[error("{message}")]
    Local { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    /// No build id: checks are off.
    Dev,
    /// Not checked yet in this session.
    Unchecked,
    Checking,
    UpToDate,
    /// A newer build exists; the download starts at once.
    Available,
    /// See `update://progress`.
    Downloading,
    /// Downloaded and verified, ready for `Restart to update`.
    Ready,
    /// The app is closing to install.
    Installing,
    // No public update manifest is available.
    NoRelease,
    // The last check or download failed; `error` says why.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct LatestBuild {
    pub version: String,
    #[specta(type = specta_typescript::Number)]
    pub build_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct UpdateStatus {
    pub state: UpdateState,
    /// The running app.
    pub version: String,
    #[specta(type = Option<specta_typescript::Number>)]
    pub build_id: Option<i64>,
    /// The newest published build, once a check succeeded.
    pub latest: Option<LatestBuild>,
    /// Notes for the builds newer than this one, newest first.
    pub pending: Vec<ReleaseEntry>,
    /// Unix seconds of the last check that reached GitHub.
    #[specta(type = Option<specta_typescript::Number>)]
    pub checked_at: Option<i64>,
    pub error: Option<UpdateError>,
}

#[derive(Debug, Clone, Copy, Serialize, Type)]
pub struct UpdateProgress {
    #[specta(type = specta_typescript::Number)]
    pub downloaded: u64,
    #[specta(type = specta_typescript::Number)]
    pub total: u64,
}

/// `latest.json`, written by `scripts/build-release.mjs`.
#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub build_id: i64,
    pub url: String,
    pub sha256: String,
    /// Detached ed25519 signature (base64) over `verify::signed_message`.
    #[serde(default)]
    pub signature: String,
    pub size: u64,
    #[serde(default, deserialize_with = "notes::lenient_vec")]
    pub releases: Vec<ReleaseEntry>,
}

#[derive(Default)]
struct Inner {
    status: Option<UpdateStatus>,
    /// Never replace the manifest independently of its verified installer.
    staged: Option<(ReleaseManifest, PathBuf)>,
    /// The last attempt, also a failed one, so checks do not pile up. Wall
    /// clock, because time asleep must count towards the next check.
    last_attempt: Option<SystemTime>,
}

/// Managed as Tauri state.
#[derive(Default)]
pub struct Updates {
    inner: Mutex<Inner>,
    /// A check, a download or an install runs.
    working: AtomicBool,
}

struct Working<'a>(&'a AtomicBool);

impl Drop for Working<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Updates {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) -> Option<Working<'_>> {
        self.working
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Working(&self.working))
    }
}

/// Embedded by `scripts/build-release.mjs` (unix seconds of the build).
pub fn local_build_id() -> Option<i64> {
    option_env!("OSSI_OPTIMIZER_BUILD_ID")
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|id| *id > 0)
}

fn now_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn initial() -> UpdateStatus {
    let build_id = local_build_id();
    UpdateStatus {
        state: if build_id.is_some() {
            UpdateState::Unchecked
        } else {
            UpdateState::Dev
        },
        version: env!("CARGO_PKG_VERSION").to_owned(),
        build_id,
        latest: None,
        pending: Vec::new(),
        checked_at: None,
        error: None,
    }
}

/// The last known status, without a request.
pub fn status(app: &AppHandle) -> UpdateStatus {
    app.state::<Updates>()
        .lock()
        .status
        .clone()
        .unwrap_or_else(initial)
}

fn set_status(app: &AppHandle, status: &UpdateStatus) {
    app.state::<Updates>().lock().status = Some(status.clone());
    if let Err(error) = UpdateStatusEvent(status.clone()).emit(app) {
        log::warn!("update: the status could not be sent: {error}");
    }
}

fn updates_dir() -> Result<PathBuf, UpdateError> {
    let local = |error: ossi_engine::store::StoreError| UpdateError::Local {
        message: error.to_string(),
    };
    Store::system().map_err(local)?.updates_dir().map_err(local)
}

fn fetch_manifest() -> Result<ReleaseManifest, UpdateError> {
    let deadline = Instant::now() + MANIFEST_DEADLINE;
    let body = net::fetch(
        net::MANIFEST_URL,
        "application/json",
        MANIFEST_LIMIT,
        deadline,
        &mut |_, _| {},
    )?;
    let mut manifest: ReleaseManifest =
        serde_json::from_slice(&body).map_err(|error| UpdateError::Manifest {
            message: error.to_string(),
        })?;
    manifest.releases = notes::sanitize(std::mem::take(&mut manifest.releases));
    Ok(manifest)
}

/// Checks, and downloads a newer build at once. Used by `update_check` and
/// the background thread; the status follows on `update://status`.
pub fn check_and_stage(app: &AppHandle) -> Result<UpdateStatus, UpdateError> {
    let Some(current) = local_build_id() else {
        return Ok(initial());
    };
    let updates = app.state::<Updates>();
    let Some(_working) = updates.work() else {
        return Ok(status(app));
    };
    updates.lock().last_attempt = Some(SystemTime::now());
    let previous = status(app);
    if previous.state != UpdateState::Ready {
        set_status(
            app,
            &UpdateStatus {
                state: UpdateState::Checking,
                error: None,
                ..previous.clone()
            },
        );
    }
    cycle(app, current).or_else(|error| {
        let next = check_failure(previous, &error);
        set_status(app, &next);
        if next.state == UpdateState::Failed {
            log::warn!("update: {error}");
            return Err(error);
        }
        log::info!("update: {error}");
        Ok(next)
    })
}

fn check_failure(previous: UpdateStatus, error: &UpdateError) -> UpdateStatus {
    if previous.state == UpdateState::Ready {
        return previous;
    }
    let missing = *error == UpdateError::NoRelease;
    UpdateStatus {
        state: if missing {
            UpdateState::NoRelease
        } else {
            UpdateState::Failed
        },
        checked_at: if missing {
            Some(now_s())
        } else {
            previous.checked_at
        },
        error: (!missing).then(|| error.clone()),
        ..initial()
    }
}

fn cycle(app: &AppHandle, current: i64) -> Result<UpdateStatus, UpdateError> {
    let manifest = fetch_manifest()?;
    let newer = manifest.build_id > current;
    log::info!(
        "update: this build {current}, published {} ({})",
        manifest.build_id,
        if newer { "newer" } else { "up to date" }
    );
    let updates = app.state::<Updates>();
    let mut status = UpdateStatus {
        state: if newer {
            UpdateState::Available
        } else {
            UpdateState::UpToDate
        },
        latest: Some(LatestBuild {
            version: manifest.version.clone(),
            build_id: manifest.build_id,
        }),
        pending: if newer {
            notes::between(&manifest.releases, current, manifest.build_id)
        } else {
            Vec::new()
        },
        checked_at: Some(now_s()),
        error: None,
        ..initial()
    };
    if !newer {
        updates.lock().staged = None;
        set_status(app, &status);
        return Ok(status);
    }
    // A refresh must not replace a ready build with a different file for the same id.
    if updates
        .lock()
        .staged
        .as_ref()
        .is_some_and(|(old, path)| old.build_id == manifest.build_id && path.exists())
    {
        let ready = UpdateStatus {
            checked_at: status.checked_at,
            ..self::status(app)
        };
        set_status(app, &ready);
        return Ok(ready);
    }
    status.state = UpdateState::Downloading;
    set_status(app, &status);
    let path = download(app, &manifest).or_else(|error| {
        if !matches!(error, UpdateError::Network { .. }) {
            return Err(error);
        }
        // One retry for a connection that dropped in the middle.
        log::info!("update: the download failed ({error}); trying again in 3 s");
        std::thread::sleep(Duration::from_secs(3));
        download(app, &manifest)
    })?;
    log::info!(
        "update: build {} downloaded to {}",
        manifest.build_id,
        path.display()
    );
    updates.lock().staged = Some((manifest, path));
    status.state = UpdateState::Ready;
    set_status(app, &status);
    Ok(status)
}

fn installer_path(dir: &Path, build_id: i64) -> PathBuf {
    dir.join(format!("ossi-optimizer-update-{build_id}.exe"))
}

type InstallerFetch<'a> = &'a mut dyn for<'b> FnMut(ChunkSink<'b>) -> Result<(), UpdateError>;

/// Streams the download through a temporary `.download` file while hashing
/// the bytes, then verifies the digest and signature before putting the
/// installer in place. Any failure removes the temporary file.
fn write_installer(
    path: &Path,
    manifest: &ReleaseManifest,
    progress: &mut dyn FnMut(u64, Option<u64>),
    fetch: InstallerFetch<'_>,
) -> Result<(), UpdateError> {
    let temp = path.with_extension("download");
    let local = |action: &str, error: std::io::Error| UpdateError::Local {
        message: format!("{} could not be {action}: {error}", temp.display()),
    };
    let mut file = std::fs::File::create(&temp).map_err(|error| local("written", error))?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    let result = {
        let mut on_chunk = |chunk: &[u8], _read: u64, announced: Option<u64>| {
            file.write_all(chunk)
                .map_err(|error| format!("{} could not be written: {error}", temp.display()))?;
            hasher.update(chunk);
            downloaded += chunk.len() as u64;
            progress(downloaded, announced);
            Ok(())
        };
        fetch(&mut on_chunk)
    };
    if let Err(error) = result {
        drop(file);
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    drop(file);
    let digest = hasher.finalize();
    if let Err(error) = verify::verify_digest(&verify::digest_hex(digest.as_slice()), manifest) {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        UpdateError::Local {
            message: format!("{} could not be replaced: {error}", path.display()),
        }
    })
}

/// Downloads and verifies the installer into the protected updates folder,
/// or reuses one that is already there and still verifies.
fn download(app: &AppHandle, manifest: &ReleaseManifest) -> Result<PathBuf, UpdateError> {
    if manifest.url.is_empty() || manifest.sha256.is_empty() || manifest.signature.is_empty() {
        return Err(UpdateError::Manifest {
            message: "the address, hash or signature is missing".into(),
        });
    }
    if manifest.size > MAX_INSTALLER_BYTES {
        return Err(UpdateError::Manifest {
            message: format!("the installer is larger than {MAX_INSTALLER_BYTES} bytes"),
        });
    }
    let dir = updates_dir()?;
    let path = installer_path(&dir, manifest.build_id);
    if verify::verify_file(&path, manifest).is_ok() {
        log::info!("update: reusing {}", path.display());
        return Ok(path);
    }
    let _ = std::fs::remove_file(&path);
    if let Some(current) = local_build_id() {
        install::tidy(&dir, current);
    }
    let total = manifest.size;
    let mut sent = 0u64;
    let deadline = Instant::now() + DOWNLOAD_DEADLINE;
    let mut progress = |downloaded: u64, announced: Option<u64>| {
        if downloaded >= sent + PROGRESS_STEP || Some(downloaded) == announced {
            sent = downloaded;
            let progress = UpdateProgress {
                downloaded,
                total: announced.unwrap_or(total).max(downloaded),
            };
            if let Err(error) = UpdateProgressEvent(progress).emit(app) {
                log::warn!("update: progress could not be sent: {error}");
            }
        }
    };
    write_installer(&path, manifest, &mut progress, &mut |on_chunk| {
        net::download(
            &manifest.url,
            "application/octet-stream",
            MAX_INSTALLER_BYTES,
            deadline,
            on_chunk,
        )
    })?;
    Ok(path)
}

fn version_badge(target: &str) -> String {
    let current = env!("CARGO_PKG_VERSION");
    match target.trim() {
        "" => format!("v{current}"),
        t if t == current => format!("v{t}"),
        t => format!("v{current} \u{2192} v{t}"),
    }
}

/// `Restart to update`: checks that nothing runs or waits, verifies the
/// installer again just before it runs, keeps the notes for after the
/// restart, starts the install chain and exits.
pub fn install(app: &AppHandle, build_id: i64) -> Result<(), UpdateError> {
    let current = local_build_id().ok_or(UpdateError::NotInstalled)?;
    let updates = app.state::<Updates>();
    let Some(_working) = updates.work() else {
        return Err(UpdateError::Working);
    };
    let state = app.state::<AppState>();
    let _task = state.begin().map_err(|_| UpdateError::TaskRunning)?;
    install::ensure_nothing_waits()?;

    let previous = status(app);
    let (manifest, installer) = updates
        .lock()
        .staged
        .clone()
        .filter(|(m, _)| {
            previous.state == UpdateState::Ready && m.build_id > current && m.build_id == build_id
        })
        .ok_or(UpdateError::Working)?;
    // Restart only uses the already staged build. A broken cache needs a new check.
    if let Err(error) = verify::verify_file(&installer, &manifest) {
        updates.lock().staged = None;
        set_status(
            app,
            &UpdateStatus {
                state: UpdateState::Failed,
                error: Some(error.clone()),
                ..previous
            },
        );
        return Err(error);
    }
    let dir = updates_dir()?;
    notes::persist(
        current,
        manifest.build_id,
        &manifest.version,
        &manifest.releases,
    );
    set_status(
        app,
        &UpdateStatus {
            state: UpdateState::Installing,
            error: None,
            ..previous.clone()
        },
    );
    if let Err(error) = install::spawn(&dir, &installer, &version_badge(&manifest.version)) {
        set_status(
            app,
            &UpdateStatus {
                error: Some(error.clone()),
                ..previous
            },
        );
        return Err(error);
    }
    log::info!("update: closing to install build {}", manifest.build_id);
    app.exit(0);
    Ok(())
}

/// The notes of the update that just finished, if not seen yet.
pub fn whats_new() -> Option<WhatsNew> {
    notes::read(local_build_id()?)
}

pub fn dismiss_whats_new() -> Result<(), UpdateError> {
    notes::dismiss().map_err(|message| UpdateError::Local { message })
}

fn auto_check_enabled() -> bool {
    local_build_id().is_some() && !cfg!(debug_assertions)
}

/// How long ago the last attempt began. A clock set backwards counts as long
/// ago, so the next round checks instead of waiting for the clock to catch up.
fn last_attempt_age(app: &AppHandle) -> Option<Duration> {
    app.state::<Updates>()
        .lock()
        .last_attempt
        .map(|at| at.elapsed().unwrap_or(Duration::MAX))
}

/// `None` when the background thread should check now; otherwise how long it
/// sleeps before it asks again. While the engine works, the check waits, and
/// a recent attempt (a manual or focus check) counts as this round's.
fn next_wait(busy: bool, last_attempt_age: Option<Duration>) -> Option<Duration> {
    if busy {
        return Some(DEFERRED_CHECK_RETRY);
    }
    match last_attempt_age {
        Some(age) if age < PERIODIC_CHECK_INTERVAL => {
            Some((PERIODIC_CHECK_INTERVAL - age).clamp(Duration::from_secs(1), BACKGROUND_TICK))
        }
        _ => None,
    }
}

/// Before the first attempt the startup check is already on its way.
fn focus_should_check(busy: bool, last_attempt_age: Option<Duration>) -> bool {
    !busy && last_attempt_age.is_some_and(|age| age >= FOCUS_CHECK_MIN_AGE)
}

/// Called when the window comes to the front: a stale status is refreshed
/// where the user looks, so a build published meanwhile shows up.
pub fn check_when_focused(app: &AppHandle) {
    if !auto_check_enabled()
        || !focus_should_check(app.state::<AppState>().is_busy(), last_attempt_age(app))
    {
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("update-focus".into())
        .spawn(move || {
            if let Err(error) = check_and_stage(&app) {
                log::info!("update: the check on focus failed: {error}");
            }
        });
    if let Err(error) = spawned {
        log::warn!("update: the check on focus could not start: {error}");
    }
}

/// Checks 15 seconds after start, then once an hour and when the window
/// comes to the front after 10 minutes, only in release builds with a build
/// id. A failed check (offline) is tried again next round.
pub fn start(app: &AppHandle) {
    if !auto_check_enabled() {
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("update".into())
        .spawn(move || {
            if let (Ok(dir), Some(current)) = (updates_dir(), local_build_id()) {
                install::tidy(&dir, current);
            }
            let mut wait = STARTUP_CHECK_DELAY;
            loop {
                std::thread::sleep(wait);
                let busy = app.state::<AppState>().is_busy();
                if let Some(next) = next_wait(busy, last_attempt_age(&app)) {
                    wait = next;
                    continue;
                }
                if let Err(error) = check_and_stage(&app) {
                    log::info!("update: the background check failed: {error}");
                }
                wait = BACKGROUND_TICK;
            }
        });
    if let Err(error) = spawned {
        log::error!("update: the background thread could not start: {error}");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    #[test]
    fn missing_manifest_is_not_a_failed_or_successful_version_comparison() {
        let status = check_failure(initial(), &UpdateError::NoRelease);
        assert_eq!(status.state, UpdateState::NoRelease);
        assert!(status.error.is_none() && status.checked_at.is_some());
        assert_eq!(
            check_failure(status, &UpdateError::Integrity).state,
            UpdateState::Failed
        );
    }

    #[test]
    fn failed_refresh_preserves_the_previous_ready_build_and_notes() {
        let ready = UpdateStatus {
            state: UpdateState::Ready,
            latest: Some(LatestBuild {
                version: "1".into(),
                build_id: 42,
            }),
            ..initial()
        };
        assert_eq!(check_failure(ready.clone(), &UpdateError::Integrity), ready);
    }

    #[test]
    fn the_background_check_waits_and_skips_recent_attempts() {
        let minutes = |m: u64| Duration::from_secs(m * 60);
        assert_eq!(next_wait(false, None), None);
        assert_eq!(next_wait(false, Some(minutes(61))), None);
        assert_eq!(next_wait(false, Some(Duration::MAX)), None);
        assert_eq!(next_wait(true, None), Some(DEFERRED_CHECK_RETRY));
        assert_eq!(next_wait(false, Some(minutes(57))), Some(minutes(3)));
        // Never sleeps past a tick, so waking from sleep is noticed soon.
        assert_eq!(next_wait(false, Some(minutes(1))), Some(BACKGROUND_TICK));
        let just_before = PERIODIC_CHECK_INTERVAL - Duration::from_millis(1);
        assert_eq!(
            next_wait(false, Some(just_before)),
            Some(Duration::from_secs(1))
        );
    }

    #[test]
    fn focus_checks_only_a_stale_status_while_idle() {
        let minutes = |m: u64| Duration::from_secs(m * 60);
        assert!(!focus_should_check(false, None));
        assert!(!focus_should_check(false, Some(minutes(9))));
        assert!(focus_should_check(false, Some(minutes(10))));
        assert!(focus_should_check(false, Some(Duration::MAX)));
        assert!(!focus_should_check(true, Some(minutes(30))));
    }

    #[test]
    fn the_manifest_keeps_good_notes_and_needs_no_signature_to_parse() {
        let manifest: ReleaseManifest = serde_json::from_str(
            r#"{"version":"0.2.0","build_id":5,"url":"https://github.com/x","sha256":"",
                "size":1,"releases":[{"version":"0.2.0","build_id":5,"changes":[
                {"kind":"new","text":"ok"}]}, 42]}"#,
        )
        .unwrap();
        assert_eq!(manifest.releases.len(), 1);
        assert!(manifest.signature.is_empty());
    }

    #[test]
    fn the_badge_shows_the_step() {
        let current = env!("CARGO_PKG_VERSION");
        assert_eq!(version_badge(""), format!("v{current}"));
        assert_eq!(version_badge(current), format!("v{current}"));
        assert_eq!(
            version_badge("9.9.9"),
            format!("v{current} \u{2192} v9.9.9")
        );
    }

    const TEST_BYTES: &[u8] = b"ossi-optimizer fake installer bytes for test";
    const TEST_SHA256: &str = "2f5cdc31fe02bce0c33ebdc75dc040108d0b8aa86a1d26cc74c2cd28c64393fe";
    const TEST_BUILD: i64 = 9_999_999_999;
    const TEST_SIG: &str =
        "3eJF+DBXWO5XeQ34h6mtfv/5gTX6AlG/wksXku1AEWs7KakmMZAA38ykFViDidealTup4apFgF8fJ/1KLQWxBw==";

    fn test_manifest() -> ReleaseManifest {
        ReleaseManifest {
            version: "0.1.0".into(),
            build_id: TEST_BUILD,
            url: "https://github.com/Oscar0912351/optimizer/releases/download/x/setup.exe".into(),
            sha256: TEST_SHA256.into(),
            signature: TEST_SIG.into(),
            size: TEST_BYTES.len() as u64,
            releases: Vec::new(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ossi-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn write_installer_streams_and_verifies_through_the_download_file() {
        let dir = scratch("stream");
        let path = installer_path(&dir, TEST_BUILD);
        let manifest = test_manifest();
        let mut seen = Vec::new();
        let mut progress = |downloaded: u64, announced: Option<u64>| {
            assert_eq!(announced, Some(TEST_BYTES.len() as u64));
            seen.push(downloaded);
        };
        let mut fetch = |on_chunk: ChunkSink<'_>| {
            let mut read = 0u64;
            for chunk in TEST_BYTES.chunks(5) {
                read += chunk.len() as u64;
                on_chunk(chunk, read, Some(TEST_BYTES.len() as u64))
                    .map_err(|message| UpdateError::Local { message })?;
            }
            Ok(())
        };
        write_installer(&path, &manifest, &mut progress, &mut fetch).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), TEST_BYTES);
        assert!(!path.with_extension("download").exists());
        assert_eq!(seen.last().copied(), Some(TEST_BYTES.len() as u64));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_or_failed_download_leaves_no_temp_or_installer() {
        let dir = scratch("bad");
        let path = installer_path(&dir, TEST_BUILD);
        let manifest = test_manifest();
        let mut progress = |_: u64, _: Option<u64>| {};
        let mut bad_bytes = |on_chunk: ChunkSink<'_>| {
            let mut bytes = TEST_BYTES.to_vec();
            bytes[0] ^= 0xff;
            on_chunk(&bytes, bytes.len() as u64, Some(bytes.len() as u64))
                .map_err(|message| UpdateError::Local { message })?;
            Ok(())
        };
        assert!(matches!(
            write_installer(&path, &manifest, &mut progress, &mut bad_bytes),
            Err(UpdateError::Integrity)
        ));
        assert!(!path.exists());
        assert!(!path.with_extension("download").exists());

        let mut dropped = |_: ChunkSink<'_>| {
            Err(UpdateError::Network {
                message: "the connection dropped".into(),
            })
        };
        assert!(matches!(
            write_installer(&path, &manifest, &mut progress, &mut dropped),
            Err(UpdateError::Network { .. })
        ));
        assert!(!path.exists());
        assert!(!path.with_extension("download").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
