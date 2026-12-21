//! The Cleanup tab (16): what Windows' own Disk Cleanup handlers can remove
//! from the system drive, removing it, and optimizing the drive (16 §13).
//!
//! Nothing here is a tweak: a deletion has no snapshot and no undo. Every
//! cleanup is written to the data folder and shown in History (F6), and it
//! is never counted as a performance gain (B21). Sizes before are Windows'
//! estimates; what was freed is the change in free space, read before and
//! after (16 §1).

mod categories;
mod handlers;
mod own;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_ProgramData};

pub use categories::CleanupCost;
use categories::{Base, Category, Extra, CATEGORIES};
use handlers::{HandlerError, Mode};

use crate::measure::Cancel;
use crate::profile::storage;
use crate::profile::user::interactive_user;
use crate::profile::{Media, UnknownReason};
use crate::run::new_run_id;
use crate::store::{Store, StoreError};
use crate::sys::{process, shell, token};

/// Raised when the stored form of a cleanup changes.
pub const CLEANUP_SCHEMA: u32 = 1;
/// All handlers are measured at once; one that takes longer is shown as
/// unknown instead of holding up the list. Update Cleanup is the slow one.
const SCAN_LIMIT: Duration = Duration::from_secs(180);
const RESET_BASE_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
const OPTIMIZE_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// DISM: done, a restart completes it.
const RESTART_REQUIRED: i32 = 3010;

/// What can be cleaned in one category and what Windows estimates it frees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupItem {
    pub id: String,
    pub preselected: bool,
    pub cost: Option<CleanupCost>,
    pub irreversible: bool,
    /// Windows' estimate. `None` with `unavailable` when it could not be
    /// measured, or when Windows does not report it ahead (`/ResetBase`).
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub bytes: Option<u64>,
    pub unavailable: Option<UnknownReason>,
}

/// What optimizing the drive does on this disk (16 §13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum DriveAction {
    /// SSD: the drive is told which blocks are free.
    Retrim,
    /// HDD.
    Defragment,
    /// The media type is unknown; Windows picks.
    Optimize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupDrive {
    /// `C:`.
    pub letter: String,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub free_bytes: Option<u64>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub total_bytes: Option<u64>,
    pub action: DriveAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupScan {
    pub drive: CleanupDrive,
    /// In the order of the table: what costs nothing first.
    pub items: Vec<CleanupItem>,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub read_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CleanupOutcome {
    Done,
    Failed {
        message: String,
    },
    /// Stopped before or while it ran.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupItemResult {
    pub id: String,
    /// Windows' estimate just before it cleaned, plus what the engine
    /// deleted itself.
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub estimate_bytes: Option<u64>,
    /// Files the engine left because they were in use.
    pub skipped_files: u32,
    pub outcome: CleanupOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct OptimizeResult {
    pub action: DriveAction,
    pub outcome: CleanupOutcome,
}

/// One cleanup or drive optimization, as stored and shown in History.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupRecord {
    /// Sortable by time, like a run id.
    pub id: String,
    pub schema: u32,
    pub drive: String,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub finished_at: OffsetDateTime,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub free_before: Option<u64>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub free_after: Option<u64>,
    /// Empty for a drive optimization.
    pub items: Vec<CleanupItemResult>,
    pub optimize: Option<OptimizeResult>,
}

/// Sent while a scan runs, once per category as soon as it is measured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupScanProgress {
    /// `None` when the category does not apply on this PC.
    pub item: Option<CleanupItem>,
    /// Categories measured so far, out of `total`.
    pub done: u32,
    pub total: u32,
}

/// Sent when a category starts and when it ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CleanupProgress {
    pub id: String,
    /// Zero-based place in the selection.
    pub index: u32,
    pub total: u32,
    /// `None` while it runs.
    pub outcome: Option<CleanupOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum CleanupError {
    #[error("the system drive could not be read: {reason}")]
    Unreadable { reason: UnknownReason },
    #[error("the app runs as another user than the one signed in")]
    OtherUser,
    #[error("{id} is not a cleanup category")]
    Unknown { id: String },
    #[error("nothing is selected")]
    NothingSelected,
    #[error("{store}")]
    Store { store: StoreError },
}

impl From<StoreError> for CleanupError {
    fn from(store: StoreError) -> Self {
        Self::Store { store }
    }
}

impl From<UnknownReason> for CleanupError {
    fn from(reason: UnknownReason) -> Self {
        match reason {
            UnknownReason::OtherUser => Self::OtherUser,
            reason => Self::Unreadable { reason },
        }
    }
}

/// The handlers clean the process user's temporary files and caches, so it
/// must be the user who is signed in (01 §5).
fn same_user() -> Result<(), CleanupError> {
    let user = interactive_user()?;
    if !token::process_user_sid()?.eq_ignore_ascii_case(&user.sid) {
        return Err(CleanupError::OtherUser);
    }
    Ok(())
}

fn free_bytes(drive: &str) -> Option<u64> {
    storage::free_space(drive)
        .inspect_err(|reason| {
            log::warn!("cleanup: free space on {drive} could not be read: {reason}")
        })
        .ok()
        .map(|(free, _)| free)
}

fn action(media: Option<Media>) -> DriveAction {
    match media {
        Some(Media::Ssd) => DriveAction::Retrim,
        Some(Media::Hdd) => DriveAction::Defragment,
        None => DriveAction::Optimize,
    }
}

/// The system disk's media type, when the scan of the disks can tell.
fn system_media(drive: &str) -> Option<Media> {
    let info = storage::read(&Ok(drive.to_owned()));
    info.disks
        .known()?
        .iter()
        .find(|d| d.is_system.known() == Some(&true))
        .and_then(|d| d.media.known().copied())
}

/// Known folders the engine's own roots live under.
struct Bases {
    local_app_data: Option<PathBuf>,
    program_data: Option<PathBuf>,
}

impl Bases {
    fn read() -> Self {
        let folder = |id, name: &str| {
            shell::known_folder(id)
                .inspect_err(|reason| log::warn!("cleanup: {name} could not be found: {reason}"))
                .ok()
                .map(PathBuf::from)
        };
        Self {
            local_app_data: folder(&FOLDERID_LocalAppData, "LocalAppData"),
            program_data: folder(&FOLDERID_ProgramData, "ProgramData"),
        }
    }

    fn roots(&self, category: &Category) -> Vec<PathBuf> {
        category
            .own
            .iter()
            .filter_map(|root| {
                let base = match root.base {
                    Base::LocalAppData => self.local_app_data.as_deref(),
                    Base::ProgramData => self.program_data.as_deref(),
                }?;
                Some(base.join(root.path))
            })
            .collect()
    }
}

/// The handlers of a category that this PC has.
fn present<'a>(category: &'a Category, installed: &HashSet<String>) -> Vec<&'a str> {
    category
        .handlers
        .iter()
        .copied()
        .filter(|h| installed.contains(&h.to_ascii_lowercase()))
        .collect()
}

fn installed() -> HashSet<String> {
    handlers::installed()
        .into_iter()
        .map(|h| h.to_ascii_lowercase())
        .collect()
}

/// Adds up a category's sources. Known when at least one source could be
/// measured; otherwise unknown with the first reason.
fn combine(parts: Vec<Result<u64, UnknownReason>>) -> (Option<u64>, Option<UnknownReason>) {
    let mut total = None;
    let mut reason = None;
    for part in parts {
        match part {
            Ok(bytes) => total = Some(total.unwrap_or(0) + bytes),
            Err(why) => {
                reason.get_or_insert(why);
            }
        }
    }
    match total {
        Some(bytes) => (Some(bytes), None),
        None => (None, reason),
    }
}

/// One source of a category: a handler or one of the engine's own folders.
/// `None` when the source is not on this PC.
type Part = Option<Result<u64, UnknownReason>>;

/// Waits for a free slot first: only a few sources read the drive at once.
fn measure_handler(name: &str, volume: &str, cancel: &Cancel) -> Part {
    let _permit = handlers::permit();
    match handlers::handle(name, volume, Mode::Measure, cancel.clone()) {
        Ok(bytes) => Some(Ok(bytes)),
        Err(HandlerError::Missing) => None,
        Err(HandlerError::Cancelled) => Some(Err(UnknownReason::Failed("cancelled".into()))),
        Err(HandlerError::Failed(message)) => {
            log::warn!("cleanup: {name} could not be measured: {message}");
            Some(Err(UnknownReason::Failed(message)))
        }
    }
}

fn measure_root(root: &Path) -> Part {
    let _permit = handlers::permit();
    match own::size(root) {
        Ok(Some(bytes)) => Some(Ok(bytes)),
        Ok(None) => None,
        Err(error) => Some(Err(UnknownReason::Failed(format!(
            "{} could not be read: {error}",
            root.display()
        )))),
    }
}

/// A category once all its sources have answered; `None` when it does not
/// apply on this PC.
fn measured(
    category: &Category,
    had_handler: bool,
    parts: Vec<Result<u64, UnknownReason>>,
) -> Option<CleanupItem> {
    if category.extra == Extra::ResetBase {
        return Some(item(category, None, Some(UnknownReason::NotRecorded)));
    }
    if parts.is_empty() {
        // Windows can have the handler and report nothing (S_FALSE).
        return had_handler.then(|| item(category, Some(0), None));
    }
    let (bytes, unavailable) = combine(parts);
    Some(item(category, bytes, unavailable))
}

/// What every category on this PC can free on the system drive. Reads only;
/// needs elevation for the system handlers. `progress` hears of each
/// category as soon as it is measured, in the order they finish.
pub fn scan(mut progress: impl FnMut(CleanupScanProgress)) -> Result<CleanupScan, CleanupError> {
    same_user()?;
    let drive = storage::system_drive()?;
    let volume = format!("{drive}\\");
    let installed = installed();
    let bases = Bases::read();

    // Every source at once, each on its own thread. A shared cancel lets a
    // handler that outlives the time limit stop at its next progress call.
    let started = Instant::now();
    let stop = Cancel::new();
    let (send, receive) = mpsc::channel::<(usize, Part)>();
    let mut expected = vec![0usize; CATEGORIES.len()];
    for (index, category) in CATEGORIES.iter().enumerate() {
        if category.extra == Extra::ResetBase {
            continue;
        }
        for name in present(category, &installed) {
            expected[index] += 1;
            let (send, name, volume, cancel) =
                (send.clone(), name.to_owned(), volume.clone(), stop.clone());
            drop(handlers::on_sta(move || {
                let _ = send.send((index, measure_handler(&name, &volume, &cancel)));
            }));
        }
        for root in bases.roots(category) {
            expected[index] += 1;
            let send = send.clone();
            drop(handlers::on_sta(move || {
                let _ = send.send((index, measure_root(&root)));
            }));
        }
    }
    drop(send);

    let total = CATEGORIES.len() as u32;
    let mut parts: Vec<Vec<Result<u64, UnknownReason>>> = vec![Vec::new(); CATEGORIES.len()];
    let mut answered = vec![0usize; CATEGORIES.len()];
    let mut results: Vec<Option<Option<CleanupItem>>> = vec![None; CATEGORIES.len()];
    let mut done = 0u32;
    let mut finish = |index: usize, parts: Vec<Result<u64, UnknownReason>>| {
        let category = &CATEGORIES[index];
        let item = measured(category, !present(category, &installed).is_empty(), parts);
        done += 1;
        progress(CleanupScanProgress {
            item: item.clone(),
            done,
            total,
        });
        results[index] = Some(item);
    };
    for (index, _) in expected.iter().enumerate().filter(|(_, e)| **e == 0) {
        finish(index, Vec::new());
    }
    while answered.iter().zip(&expected).any(|(a, e)| a < e) {
        let left = SCAN_LIMIT.saturating_sub(started.elapsed());
        match receive.recv_timeout(left) {
            Ok((index, part)) => {
                answered[index] += 1;
                if let Some(part) = part {
                    parts[index].push(part);
                }
                if answered[index] == expected[index] {
                    finish(index, std::mem::take(&mut parts[index]));
                }
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }
    // Ask any handler still running to stop, so it releases its drive slot
    // (`permit`) for the next scan instead of holding it in the background.
    stop.cancel();
    for index in 0..CATEGORIES.len() {
        if answered[index] < expected[index] {
            let id = CATEGORIES[index].id;
            log::warn!(
                "cleanup: {id} did not answer within {} s",
                SCAN_LIMIT.as_secs()
            );
            let mut late = std::mem::take(&mut parts[index]);
            late.push(Err(UnknownReason::Failed(format!(
                "{id} did not answer in time"
            ))));
            finish(index, late);
        }
    }
    let items = results.into_iter().flatten().flatten().collect();

    let (free, total) = match storage::free_space(&drive) {
        Ok((free, total)) => (Some(free), Some(total)),
        Err(reason) => {
            log::warn!("cleanup: free space on {drive} could not be read: {reason}");
            (None, None)
        }
    };
    let scan = CleanupScan {
        drive: CleanupDrive {
            action: action(system_media(&drive)),
            letter: drive,
            free_bytes: free,
            total_bytes: total,
        },
        items,
        read_at: OffsetDateTime::now_utc(),
    };
    log::info!(
        "cleanup: {} categories measured in {} ms",
        scan.items.len(),
        started.elapsed().as_millis()
    );
    Ok(scan)
}

/// Re-measures only the categories that ran, and keeps the rest as they were
/// read. A cleanup already touched those folders, so reading the whole list
/// again afterwards would only repeat work the user just paid for.
/// `read_at` stays the time of the first scan: the kept numbers are from
/// then, and a later time would overstate them.
pub fn remeasure(previous: &CleanupScan, ids: &[String]) -> Result<CleanupScan, CleanupError> {
    let drive = previous.drive.letter.clone();
    let volume = format!("{drive}\\");
    let installed = installed();
    let bases = Bases::read();
    let cancel = Cancel::new();
    let measure = |category: &Category| -> Option<CleanupItem> {
        let names = present(category, &installed);
        let mut parts = Vec::new();
        for name in &names {
            if let Some(part) = measure_handler(name, &volume, &cancel) {
                parts.push(part);
            }
        }
        for root in bases.roots(category) {
            if let Some(part) = measure_root(&root) {
                parts.push(part);
            }
        }
        measured(category, !names.is_empty(), parts)
    };
    let mut items = Vec::with_capacity(previous.items.len());
    for item in &previous.items {
        let fresh = ids
            .iter()
            .any(|id| id == &item.id)
            .then(|| categories::find(&item.id).and_then(measure))
            .flatten();
        items.push(fresh.unwrap_or_else(|| item.clone()));
    }
    let (free, total) = match storage::free_space(&drive) {
        Ok((free, total)) => (Some(free), Some(total)),
        Err(reason) => {
            log::warn!("cleanup: free space on {drive} could not be read: {reason}");
            (previous.drive.free_bytes, previous.drive.total_bytes)
        }
    };
    log::info!("cleanup: {} categories re-measured", ids.len());
    Ok(CleanupScan {
        drive: CleanupDrive {
            action: action(system_media(&drive)),
            letter: drive,
            free_bytes: free,
            total_bytes: total,
        },
        items,
        read_at: previous.read_at,
    })
}

fn item(
    category: &Category,
    bytes: Option<u64>,
    unavailable: Option<UnknownReason>,
) -> CleanupItem {
    CleanupItem {
        id: category.id.to_owned(),
        preselected: category.preselected,
        cost: category.cost,
        irreversible: category.irreversible,
        bytes,
        unavailable,
    }
}

/// The categories asked for, each once, in the table's order.
fn selection(ids: &[String]) -> Result<Vec<&'static Category>, CleanupError> {
    for id in ids {
        if categories::find(id).is_none() {
            return Err(CleanupError::Unknown { id: id.clone() });
        }
    }
    let chosen: Vec<&'static Category> = CATEGORIES
        .iter()
        .filter(|c| ids.iter().any(|id| id == c.id))
        .collect();
    if chosen.is_empty() {
        return Err(CleanupError::NothingSelected);
    }
    Ok(chosen)
}

fn dism_reset_base() -> Result<(), String> {
    let dism = Path::new(&shell::expand("%SystemRoot%"))
        .join("System32")
        .join("Dism.exe");
    let args = [
        "/Online",
        "/Cleanup-Image",
        "/StartComponentCleanup",
        "/ResetBase",
        "/Quiet",
    ];
    match process::run(&dism, &args, RESET_BASE_LIMIT) {
        Ok(0 | RESTART_REQUIRED) => Ok(()),
        Ok(code) => Err(format!("DISM ended with {code}")),
        Err(process::RunError::Timeout) => Err("DISM did not finish in time".into()),
        Err(process::RunError::Start(error)) => Err(format!("DISM could not start: {error}")),
    }
}

/// Cleans one category. Handlers that this PC no longer has are passed by.
fn clean(
    category: &Category,
    volume: &str,
    installed: &HashSet<String>,
    bases: &Bases,
    cancel: &Cancel,
) -> CleanupItemResult {
    let mut estimate: Option<u64> = None;
    let mut skipped = 0u32;
    let mut failures = Vec::new();
    let mut cancelled = false;
    for name in present(category, installed) {
        if cancel.is_cancelled() {
            cancelled = true;
            break;
        }
        let (name_owned, volume, cancel) = (name.to_owned(), volume.to_owned(), cancel.clone());
        let receiver =
            handlers::on_sta(move || handlers::handle(&name_owned, &volume, Mode::Purge, cancel));
        match receiver.recv() {
            Ok(Ok(bytes)) => {
                estimate = Some(estimate.unwrap_or(0) + bytes);
                log::info!("cleanup: {name} cleaned (Windows estimated {bytes} bytes)");
            }
            Ok(Err(HandlerError::Missing)) => {}
            Ok(Err(HandlerError::Cancelled)) => {
                cancelled = true;
                break;
            }
            Ok(Err(HandlerError::Failed(message))) => {
                log::warn!("cleanup: {name} failed: {message}");
                failures.push(format!("{name}: {message}"));
            }
            Err(_) => failures.push(format!("{name}: the handler thread stopped")),
        }
    }
    if !cancelled {
        for root in bases.roots(category) {
            match own::empty(&root) {
                Ok(done) => {
                    estimate = Some(estimate.unwrap_or(0) + done.deleted_bytes);
                    skipped += done.skipped;
                    log::info!(
                        "cleanup: {} emptied ({} bytes, {} files in use)",
                        root.display(),
                        done.deleted_bytes,
                        done.skipped
                    );
                }
                Err(error) => failures.push(format!("{}: {error}", root.display())),
            }
        }
        if category.extra == Extra::ResetBase {
            if cancel.is_cancelled() {
                cancelled = true;
            } else if let Err(message) = dism_reset_base() {
                log::warn!("cleanup: /ResetBase failed: {message}");
                failures.push(message);
            } else {
                log::info!("cleanup: the component store was reset");
            }
        }
    }
    let outcome = if cancelled {
        CleanupOutcome::Cancelled
    } else if failures.is_empty() {
        CleanupOutcome::Done
    } else {
        CleanupOutcome::Failed {
            message: failures.join("; "),
        }
    };
    CleanupItemResult {
        id: category.id.to_owned(),
        estimate_bytes: estimate,
        skipped_files: skipped,
        outcome,
    }
}

/// Cleans the chosen categories on the system drive, one after another,
/// and stores what happened. Holds the data folder's lock (05 §3).
/// `cancel` stops after the handler that runs, or asks it to stop.
pub fn run(
    store: &Store,
    ids: &[String],
    cancel: &Cancel,
    mut progress: impl FnMut(CleanupProgress),
) -> Result<CleanupRecord, CleanupError> {
    let chosen = selection(ids)?;
    same_user()?;
    let drive = storage::system_drive()?;
    let volume = format!("{drive}\\");
    let _lock = store.lock()?;
    let installed = installed();
    let bases = Bases::read();
    let started_at = OffsetDateTime::now_utc();
    let free_before = free_bytes(&drive);
    let total = chosen.len() as u32;
    let mut items = Vec::new();
    for (index, category) in chosen.iter().enumerate() {
        let step = |outcome| CleanupProgress {
            id: category.id.to_owned(),
            index: index as u32,
            total,
            outcome,
        };
        let result = if cancel.is_cancelled() {
            CleanupItemResult {
                id: category.id.to_owned(),
                estimate_bytes: None,
                skipped_files: 0,
                outcome: CleanupOutcome::Cancelled,
            }
        } else {
            progress(step(None));
            clean(category, &volume, &installed, &bases, cancel)
        };
        progress(step(Some(result.outcome.clone())));
        items.push(result);
    }
    let record = CleanupRecord {
        id: new_run_id(started_at),
        schema: CLEANUP_SCHEMA,
        free_after: free_bytes(&drive),
        drive,
        started_at,
        finished_at: OffsetDateTime::now_utc(),
        free_before,
        items,
        optimize: None,
    };
    store.save_cleanup(&record)?;
    log::info!(
        "cleanup: {} done, free space {:?} -> {:?}",
        record.id,
        record.free_before,
        record.free_after
    );
    Ok(record)
}

/// Runs Windows' own drive optimization on the system drive (`defrag /O`):
/// retrim on an SSD, defragmentation on an HDD (16 §13). Holds the lock.
pub fn optimize(store: &Store) -> Result<CleanupRecord, CleanupError> {
    let drive = storage::system_drive()?;
    let _lock = store.lock()?;
    let action = action(system_media(&drive));
    let started_at = OffsetDateTime::now_utc();
    let free_before = free_bytes(&drive);
    let defrag = Path::new(&shell::expand("%SystemRoot%"))
        .join("System32")
        .join("defrag.exe");
    log::info!("cleanup: optimizing {drive} ({action:?})");
    let outcome = match process::run(&defrag, &[&drive, "/O", "/H"], OPTIMIZE_LIMIT) {
        Ok(0) => CleanupOutcome::Done,
        Ok(code) => CleanupOutcome::Failed {
            message: format!("defrag ended with {code}"),
        },
        Err(process::RunError::Timeout) => CleanupOutcome::Failed {
            message: "defrag did not finish in time".into(),
        },
        Err(process::RunError::Start(error)) => CleanupOutcome::Failed {
            message: format!("defrag could not start: {error}"),
        },
    };
    if let CleanupOutcome::Failed { message } = &outcome {
        log::warn!("cleanup: optimizing {drive} failed: {message}");
    }
    let record = CleanupRecord {
        id: new_run_id(started_at),
        schema: CLEANUP_SCHEMA,
        free_after: free_bytes(&drive),
        drive,
        started_at,
        finished_at: OffsetDateTime::now_utc(),
        free_before,
        items: Vec::new(),
        optimize: Some(OptimizeResult { action, outcome }),
    };
    store.save_cleanup(&record)?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_categories_run_in_the_tables_order() {
        let ids = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let chosen = selection(&ids(&["cache.thumbnails", "temp.user", "temp.user"]));
        let order: Option<Vec<&str>> = chosen.ok().map(|c| c.iter().map(|c| c.id).collect());
        assert_eq!(order, Some(vec!["temp.user", "cache.thumbnails"]));
        assert_eq!(
            selection(&ids(&["temp.user", r"..\Windows"])).err(),
            Some(CleanupError::Unknown {
                id: r"..\Windows".into()
            })
        );
        assert_eq!(selection(&[]).err(), Some(CleanupError::NothingSelected));
    }

    #[test]
    fn a_category_is_known_when_one_source_is() {
        let failed = || Err(UnknownReason::Failed("x".into()));
        assert_eq!(combine(vec![Ok(5), failed(), Ok(7)]), (Some(12), None));
        assert_eq!(
            combine(vec![failed()]),
            (None, Some(UnknownReason::Failed("x".into())))
        );
    }

    #[test]
    fn the_drive_action_follows_the_media() {
        assert_eq!(action(Some(Media::Ssd)), DriveAction::Retrim);
        assert_eq!(action(Some(Media::Hdd)), DriveAction::Defragment);
        assert_eq!(action(None), DriveAction::Optimize);
    }

    #[test]
    fn handlers_are_matched_without_regard_to_case() {
        let installed: HashSet<String> = ["temporary files".to_owned()].into();
        let Some(temp) = categories::find("temp.user") else {
            panic!("temp.user is a category");
        };
        assert_eq!(present(temp, &installed), vec!["Temporary Files"]);
        let Some(shaders) = categories::find("cache.shaders") else {
            panic!("cache.shaders is a category");
        };
        assert!(present(shaders, &installed).is_empty());
    }

    #[test]
    fn a_record_reads_back_as_written() {
        let record = CleanupRecord {
            id: "0000000000000001".into(),
            schema: CLEANUP_SCHEMA,
            drive: "C:".into(),
            started_at: OffsetDateTime::UNIX_EPOCH,
            finished_at: OffsetDateTime::UNIX_EPOCH,
            free_before: Some(10),
            free_after: Some(30),
            items: vec![CleanupItemResult {
                id: "temp.user".into(),
                estimate_bytes: Some(20),
                skipped_files: 1,
                outcome: CleanupOutcome::Failed {
                    message: "in use".into(),
                },
            }],
            optimize: Some(OptimizeResult {
                action: DriveAction::Retrim,
                outcome: CleanupOutcome::Done,
            }),
        };
        let text = serde_json::to_string(&record).ok();
        let back: Option<CleanupRecord> = text.and_then(|t| serde_json::from_str(&t).ok());
        assert_eq!(back, Some(record));
    }
}
