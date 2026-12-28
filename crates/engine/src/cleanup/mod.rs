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

use std::collections::{BTreeSet, HashSet};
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
use crate::run::new_run_id_not_in;
use crate::store::{Store, StoreError};
use crate::sys::{process, shell, token};

/// Raised when the stored form of a cleanup changes.
pub const CLEANUP_SCHEMA: u32 = 1;
/// All handlers are measured at once; one that takes longer is shown as
/// unknown instead of holding up the list. Update Cleanup is the slow one.
const SCAN_LIMIT: Duration = Duration::from_secs(180);
const RESET_BASE_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
const OPTIMIZE_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// The longest one step of a cleanup may block; a hung Windows tool or
/// handler is left behind instead of holding the data folder's lock forever.
const CLEAN_STEP_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// How often a blocked cleanup wait looks at `Cancel`.
const WAIT_POLL: Duration = Duration::from_millis(100);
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
type Job = Box<dyn FnOnce(Cancel, Instant) -> Part + Send + 'static>;

/// Runs every source on its own STA thread and waits for their answers
/// until `limit`. A group whose sources did not all answer by then is
/// handed to `on_group` with `complete = false`, and the remaining sources
/// are asked to stop through their `Cancel`.
fn measure_jobs(
    expected: &[usize],
    jobs: Vec<(usize, Job)>,
    limit: Duration,
    mut on_group: impl FnMut(usize, Vec<Result<u64, UnknownReason>>, bool),
) {
    let deadline = Instant::now() + limit;
    let stop = Cancel::new();
    let (send, receive) = mpsc::channel::<(usize, Part)>();
    for (index, job) in jobs {
        let job_send = send.clone();
        let cancel = stop.clone();
        let spawned = handlers::on_sta(move || {
            let part = job(cancel, deadline);
            let _ = job_send.send((index, part));
        });
        if let Err(error) = spawned {
            log::warn!("cleanup: a source thread could not start: {error}");
            let failed = Some(Err(UnknownReason::Failed(format!(
                "the source could not start: {error}"
            ))));
            let _ = send.send((index, failed));
        }
    }
    drop(send);

    let total = expected.len();
    let mut parts: Vec<Vec<Result<u64, UnknownReason>>> = vec![Vec::new(); total];
    let mut answered = vec![0usize; total];
    for (index, &count) in expected.iter().enumerate() {
        if count == 0 {
            on_group(index, Vec::new(), true);
        }
    }
    while answered.iter().zip(expected).any(|(a, e)| a < e) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match receive.recv_timeout(left) {
            Ok((index, part)) => {
                if index >= total || answered[index] >= expected[index] {
                    continue;
                }
                answered[index] += 1;
                if let Some(part) = part {
                    parts[index].push(part);
                }
                if answered[index] == expected[index] {
                    on_group(index, std::mem::take(&mut parts[index]), true);
                }
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
        }
    }
    // Ask sources still running to stop, so those waiting for a drive slot
    // leave instead of keeping one for the next scan (16 §9).
    stop.cancel();
    for index in 0..total {
        if answered[index] < expected[index] {
            on_group(index, std::mem::take(&mut parts[index]), false);
        }
    }
}

enum Wait<T> {
    Done(T),
    Cancelled,
    TimedOut,
    Disconnected,
}

/// Waits for a worker's answer until `limit`, looking at `cancel` between
/// short waits instead of blocking on the worker forever.
fn wait_for<T>(receiver: &mpsc::Receiver<T>, cancel: &Cancel, limit: Duration) -> Wait<T> {
    let deadline = Instant::now() + limit;
    loop {
        match receiver.try_recv() {
            Ok(value) => return Wait::Done(value),
            Err(mpsc::TryRecvError::Disconnected) => return Wait::Disconnected,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if cancel.is_cancelled() {
            return Wait::Cancelled;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Wait::TimedOut;
        }
        match receiver.recv_timeout(left.min(WAIT_POLL)) {
            Ok(value) => return Wait::Done(value),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Wait::Disconnected,
        }
    }
}

fn permit_failure(cancel: &Cancel) -> UnknownReason {
    if cancel.is_cancelled() {
        UnknownReason::Failed("cancelled".into())
    } else {
        UnknownReason::Failed("no free drive slot in time".into())
    }
}

/// Waits for a free slot first: only a few sources read the drive at once.
fn measure_handler(name: &str, volume: &str, cancel: &Cancel, deadline: Instant) -> Part {
    let Some(_permit) = handlers::permit(cancel, deadline) else {
        return Some(Err(permit_failure(cancel)));
    };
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

fn measure_root(root: &Path, cancel: &Cancel, deadline: Instant) -> Part {
    let Some(_permit) = handlers::permit(cancel, deadline) else {
        return Some(Err(permit_failure(cancel)));
    };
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
    // source that outlives the time limit stop at its next progress call.
    let started = Instant::now();
    let mut expected = vec![0usize; CATEGORIES.len()];
    let mut jobs: Vec<(usize, Job)> = Vec::new();
    for (index, category) in CATEGORIES.iter().enumerate() {
        if category.extra == Extra::ResetBase {
            continue;
        }
        for name in present(category, &installed) {
            expected[index] += 1;
            let name = name.to_owned();
            let volume = volume.clone();
            jobs.push((
                index,
                Box::new(move |cancel, deadline| {
                    measure_handler(&name, &volume, &cancel, deadline)
                }),
            ));
        }
        for root in bases.roots(category) {
            expected[index] += 1;
            jobs.push((
                index,
                Box::new(move |cancel, deadline| measure_root(&root, &cancel, deadline)),
            ));
        }
    }

    let total = CATEGORIES.len() as u32;
    let mut results: Vec<Option<Option<CleanupItem>>> = vec![None; CATEGORIES.len()];
    let mut done = 0u32;
    measure_jobs(&expected, jobs, SCAN_LIMIT, |index, mut parts, complete| {
        let category = &CATEGORIES[index];
        if !complete {
            let id = category.id;
            log::warn!(
                "cleanup: {id} did not answer within {} s",
                SCAN_LIMIT.as_secs()
            );
            parts.push(Err(UnknownReason::Failed(format!(
                "{id} did not answer in time"
            ))));
        }
        let item = measured(category, !present(category, &installed).is_empty(), parts);
        done += 1;
        progress(CleanupScanProgress {
            item: item.clone(),
            done,
            total,
        });
        results[index] = Some(item);
    });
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
    let mut wanted = vec![false; CATEGORIES.len()];
    let mut expected = vec![0usize; CATEGORIES.len()];
    let mut jobs: Vec<(usize, Job)> = Vec::new();
    for (index, category) in CATEGORIES.iter().enumerate() {
        if !ids.iter().any(|id| id == category.id)
            || !previous.items.iter().any(|item| item.id == category.id)
        {
            continue;
        }
        wanted[index] = true;
        for name in present(category, &installed) {
            expected[index] += 1;
            let name = name.to_owned();
            let volume = volume.clone();
            jobs.push((
                index,
                Box::new(move |cancel, deadline| {
                    measure_handler(&name, &volume, &cancel, deadline)
                }),
            ));
        }
        for root in bases.roots(category) {
            expected[index] += 1;
            jobs.push((
                index,
                Box::new(move |cancel, deadline| measure_root(&root, &cancel, deadline)),
            ));
        }
    }
    let mut fresh: Vec<Option<CleanupItem>> = vec![None; CATEGORIES.len()];
    measure_jobs(&expected, jobs, SCAN_LIMIT, |index, mut parts, complete| {
        if !wanted[index] {
            return;
        }
        let category = &CATEGORIES[index];
        if !complete {
            let id = category.id;
            log::warn!(
                "cleanup: {id} did not answer within {} s",
                SCAN_LIMIT.as_secs()
            );
            parts.push(Err(UnknownReason::Failed(format!(
                "{id} did not answer in time"
            ))));
        }
        fresh[index] = measured(category, !present(category, &installed).is_empty(), parts);
    });
    let mut items = Vec::with_capacity(previous.items.len());
    for item in &previous.items {
        let index = CATEGORIES.iter().position(|c| c.id == item.id);
        let updated = index.and_then(|index| fresh[index].take());
        items.push(updated.unwrap_or_else(|| item.clone()));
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

enum ResetBase {
    Done,
    Cancelled,
    Failed(String),
}

fn dism_reset_base(cancel: &Cancel) -> ResetBase {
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
    match process::run_until(&dism, &args, RESET_BASE_LIMIT, Some(cancel)) {
        Ok(0 | RESTART_REQUIRED) => ResetBase::Done,
        Ok(code) => ResetBase::Failed(format!("DISM ended with {code}")),
        Err(process::RunError::Timeout) => ResetBase::Failed("DISM did not finish in time".into()),
        Err(process::RunError::Cancelled) => ResetBase::Cancelled,
        Err(process::RunError::Start(error)) => {
            ResetBase::Failed(format!("DISM could not start: {error}"))
        }
    }
}

/// Runs `work` on a plain thread and waits for it with cancel and timeout,
/// so a slow folder walk or tool cannot hold the cleanup forever.
fn run_waited<T: Send + 'static>(
    name: &'static str,
    cancel: &Cancel,
    work: impl FnOnce() -> T + Send + 'static,
) -> Wait<T> {
    let (send, receive) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = send.send(work());
        });
    match spawned {
        Ok(_) => wait_for(&receive, cancel, CLEAN_STEP_LIMIT),
        Err(error) => {
            log::warn!("cleanup: the {name} thread could not start: {error}");
            Wait::Disconnected
        }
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
        let (name_owned, volume, handler_cancel) =
            (name.to_owned(), volume.to_owned(), cancel.clone());
        let receiver = match handlers::on_sta(move || {
            handlers::handle(&name_owned, &volume, Mode::Purge, handler_cancel)
        }) {
            Ok(receiver) => receiver,
            Err(error) => {
                log::warn!("cleanup: {name} could not start: {error}");
                failures.push(format!(
                    "{name}: the handler thread could not start: {error}"
                ));
                continue;
            }
        };
        match wait_for(&receiver, cancel, CLEAN_STEP_LIMIT) {
            Wait::Done(Ok(bytes)) => {
                estimate = Some(estimate.unwrap_or(0) + bytes);
                log::info!("cleanup: {name} cleaned (Windows estimated {bytes} bytes)");
                if cancel.is_cancelled() {
                    cancelled = true;
                    break;
                }
            }
            Wait::Done(Err(HandlerError::Missing)) => {}
            Wait::Done(Err(HandlerError::Cancelled)) => {
                cancelled = true;
                break;
            }
            Wait::Done(Err(HandlerError::Failed(message))) => {
                log::warn!("cleanup: {name} failed: {message}");
                failures.push(format!("{name}: {message}"));
            }
            Wait::Cancelled => {
                cancelled = true;
                break;
            }
            Wait::TimedOut => {
                log::warn!("cleanup: {name} did not finish in time");
                failures.push(format!("{name}: the handler did not finish in time"));
            }
            Wait::Disconnected => failures.push(format!("{name}: the handler thread stopped")),
        }
    }
    if !cancelled {
        for root in bases.roots(category) {
            if cancel.is_cancelled() {
                cancelled = true;
                break;
            }
            let root_cancel = cancel.clone();
            let worker_root = root.clone();
            match run_waited("cleanup-empty", cancel, move || {
                own::empty(&worker_root, &root_cancel)
            }) {
                Wait::Done(Ok(done)) => {
                    estimate = Some(estimate.unwrap_or(0) + done.deleted_bytes);
                    skipped += done.skipped;
                    log::info!(
                        "cleanup: {} emptied ({} bytes, {} files in use)",
                        root.display(),
                        done.deleted_bytes,
                        done.skipped
                    );
                    if cancel.is_cancelled() {
                        cancelled = true;
                        break;
                    }
                }
                Wait::Done(Err(error)) => failures.push(format!("{}: {error}", root.display())),
                Wait::Cancelled => {
                    cancelled = true;
                    break;
                }
                Wait::TimedOut => {
                    failures.push(format!("{}: did not finish in time", root.display()))
                }
                Wait::Disconnected => {
                    failures.push(format!("{}: the thread stopped", root.display()))
                }
            }
        }
    }
    if !cancelled && category.extra == Extra::ResetBase {
        if cancel.is_cancelled() {
            cancelled = true;
        } else {
            let reset_cancel = cancel.clone();
            match run_waited("cleanup-dism", cancel, move || {
                dism_reset_base(&reset_cancel)
            }) {
                Wait::Done(ResetBase::Done) => log::info!("cleanup: the component store was reset"),
                Wait::Done(ResetBase::Cancelled) | Wait::Cancelled => cancelled = true,
                Wait::Done(ResetBase::Failed(message)) => {
                    log::warn!("cleanup: /ResetBase failed: {message}");
                    failures.push(message);
                }
                Wait::TimedOut => {
                    log::warn!("cleanup: /ResetBase did not finish in time");
                    failures.push("DISM did not finish in time".into());
                }
                Wait::Disconnected => failures.push("DISM stopped".into()),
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
    let taken: BTreeSet<String> = store.cleanup_ids()?;
    let record = CleanupRecord {
        id: new_run_id_not_in(started_at, &taken),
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
        Err(process::RunError::Cancelled) => CleanupOutcome::Failed {
            message: "defrag was cancelled".into(),
        },
        Err(process::RunError::Start(error)) => CleanupOutcome::Failed {
            message: format!("defrag could not start: {error}"),
        },
    };
    if let CleanupOutcome::Failed { message } = &outcome {
        log::warn!("cleanup: optimizing {drive} failed: {message}");
    }
    let taken: BTreeSet<String> = store.cleanup_ids()?;
    let record = CleanupRecord {
        id: new_run_id_not_in(started_at, &taken),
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

    #[test]
    fn a_wait_ends_at_its_limit_or_when_cancelled() {
        let (_send, receive) = mpsc::channel::<u32>();
        let started = Instant::now();
        assert!(matches!(
            wait_for(&receive, &Cancel::new(), Duration::from_millis(40)),
            Wait::TimedOut
        ));
        assert!(started.elapsed() < Duration::from_secs(1));

        let (send, receive) = mpsc::channel::<u32>();
        send.send(7).ok();
        assert!(matches!(
            wait_for(&receive, &Cancel::new(), Duration::from_secs(1)),
            Wait::Done(7)
        ));

        let (_send, receive) = mpsc::channel::<u32>();
        let cancel = Cancel::new();
        let waiter_cancel = cancel.clone();
        let handle = std::thread::spawn(move || {
            let started = Instant::now();
            let outcome = wait_for(&receive, &waiter_cancel, Duration::from_secs(30));
            (matches!(outcome, Wait::Cancelled), started.elapsed())
        });
        std::thread::sleep(Duration::from_millis(40));
        cancel.cancel();
        let Ok((cancelled, elapsed)) = handle.join() else {
            panic!("the wait thread stopped unexpectedly");
        };
        assert!(cancelled);
        assert!(elapsed < Duration::from_secs(1));
    }

    #[test]
    fn sources_that_do_not_answer_before_the_limit_are_cancelled() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        type Group = (usize, Vec<Result<u64, UnknownReason>>, bool);

        let cancel_seen = Arc::new(AtomicBool::new(false));
        let flag = cancel_seen.clone();
        let expected = [2usize, 1usize];
        let jobs: Vec<(usize, Job)> = vec![
            (
                0,
                Box::new(move |cancel: Cancel, _deadline| {
                    cancel.wait_until(Instant::now() + Duration::from_secs(5));
                    if cancel.is_cancelled() {
                        flag.store(true, Ordering::SeqCst);
                    }
                    None
                }),
            ),
            (0, Box::new(|_, _| Some(Ok(10)))),
            (1, Box::new(|_, _| Some(Ok(20)))),
        ];
        let mut groups: Vec<Group> = Vec::new();
        let started = Instant::now();
        measure_jobs(
            &expected,
            jobs,
            Duration::from_millis(80),
            |index, parts, complete| groups.push((index, parts, complete)),
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(groups
            .iter()
            .any(|(index, parts, complete)| *index == 1 && *complete && parts == &vec![Ok(20)]));
        let unfinished = groups
            .iter()
            .find(|(index, _, complete)| *index == 0 && !*complete);
        assert_eq!(
            unfinished.map(|(_, parts, _)| parts.clone()),
            Some(vec![Ok(10)])
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while !cancel_seen.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            cancel_seen.load(Ordering::SeqCst),
            "the unfinished source was not asked to stop"
        );
    }
}
