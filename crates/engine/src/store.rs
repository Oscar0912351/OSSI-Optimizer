//! The data folder (01 §4, 05 §11): runs, deselections and the machine-wide
//! lock under `%ProgramData%\OSSI Optimizer`. Every file is written
//! atomically: a temporary file, flushed, then renamed over the old one.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use windows::Win32::UI::Shell::FOLDERID_ProgramData;

use crate::cleanup::CleanupRecord;
use crate::clocks::ClockState;
use crate::planner::Preferences;
use crate::run::{valid_run_id, Run};
use crate::sys::{acl, shell, token};

const FOLDER: &str = "OSSI Optimizer";
const RUNS: &str = "runs";
const RUNS_CORRUPT: &str = "runs-corrupt";
const CLEANUPS: &str = "cleanups";
const PREFERENCES: &str = "preferences.json";
const CLOCKS: &str = "clocks.json";
const LOCK: &str = "apply.lock";
const UPDATES: &str = "updates";
/// ERROR_SHARING_VIOLATION: another process holds the lock file.
const SHARING_VIOLATION: i32 = 32;

/// Folders already checked in this process. A write checks again, because
/// only a write can be made to land in a folder someone else controls.
fn checked() -> &'static Mutex<HashSet<PathBuf>> {
    static CHECKED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    CHECKED.get_or_init(Default::default)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs (and cleanups) parsed in this process, keyed by file. A file that did
/// not change cannot parse differently, so a start-up check, the History tab
/// and an apply share one parse per run instead of one each.
struct Parsed {
    length: u64,
    modified: Option<SystemTime>,
    run: Run,
}

const PARSED_LIMIT: usize = 256;

fn parsed() -> &'static Mutex<HashMap<String, Parsed>> {
    static PARSED: OnceLock<Mutex<HashMap<String, Parsed>>> = OnceLock::new();
    PARSED.get_or_init(Default::default)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum StoreError {
    /// The folder exists but is not ours; the engine neither applies nor
    /// restores (05 §11).
    #[error("the data folder {path} cannot be trusted: {why}")]
    NotTrusted { path: String, why: String },
    /// Creating the folder needs elevation.
    #[error("the data folder does not exist, and creating it needs elevation")]
    NeedsElevation,
    /// Another apply or undo is running, perhaps from `ossi-opt` (05 §3).
    #[error("another apply or undo is running on this PC")]
    Busy,
    #[error("{path} could not be {action}: {message}")]
    Io {
        path: String,
        action: String,
        message: String,
    },
    #[error("{path} is damaged: {message}")]
    Corrupt { path: String, message: String },
}

fn io(path: &Path, action: &str, error: impl std::fmt::Display) -> StoreError {
    StoreError::Io {
        path: path.display().to_string(),
        action: action.to_owned(),
        message: error.to_string(),
    }
}

/// The data folder. Opening it checks that it can be trusted.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

/// Held for as long as an apply or undo runs. Windows releases the file
/// when the process ends, also when it is killed.
#[derive(Debug)]
pub struct StoreLock {
    _file: File,
}

fn folder() -> Result<PathBuf, StoreError> {
    let program_data =
        shell::known_folder(&FOLDERID_ProgramData).map_err(|reason| StoreError::Io {
            path: "%ProgramData%".into(),
            action: "found".into(),
            message: reason.to_string(),
        })?;
    Ok(PathBuf::from(program_data).join(FOLDER))
}

fn check(root: &Path) -> Result<(), StoreError> {
    acl::check_private_dir(&root.to_string_lossy()).map_err(|why| StoreError::NotTrusted {
        path: root.display().to_string(),
        why,
    })
}

impl Store {
    /// The data folder for writing: created with its own access list when
    /// it does not exist, and checked every time (05 §11).
    pub fn system() -> Result<Self, StoreError> {
        let root = folder()?;
        if !root.exists() {
            if !token::is_elevated() {
                return Err(StoreError::NeedsElevation);
            }
            acl::create_private_dir(&root.to_string_lossy())
                .map_err(|e| io(&root, "created", e))?;
            lock(checked()).remove(&root);
        }
        // A write always checks the folder itself.
        lock(checked()).remove(&root);
        check(&root)?;
        lock(checked()).insert(root.clone());
        let store = Self { root };
        fs::create_dir_all(store.runs_dir()).map_err(|e| io(&store.runs_dir(), "created", e))?;
        Ok(store)
    }

    /// The data folder for reading only (dry run, history): `None` when it
    /// does not exist yet. It is checked like `system`.
    pub fn existing() -> Result<Option<Self>, StoreError> {
        let root = folder()?;
        if !root.exists() {
            return Ok(None);
        }
        // Reading does not need the check again; only a write can land in a
        // folder someone else swapped in.
        if !lock(checked()).contains(&root) {
            check(&root)?;
            lock(checked()).insert(root.clone());
        }
        Ok(Some(Self { root }))
    }

    /// A folder that is not checked. Only for tests.
    #[cfg(test)]
    pub(crate) fn unchecked(root: PathBuf) -> Self {
        let store = Self { root };
        let _ = fs::create_dir_all(store.runs_dir());
        store
    }

    /// The check alone, for a folder somewhere else. Only for tests.
    #[cfg(test)]
    pub(crate) fn check_at(root: &Path) -> Result<(), StoreError> {
        check(root)
    }

    fn runs_dir(&self) -> PathBuf {
        self.root.join(RUNS)
    }

    /// The folder the app shell keeps downloaded updates in (08 §7). It
    /// inherits the data folder's access list, so only SYSTEM and
    /// Administrators can put a file there that the elevated app then runs.
    pub fn updates_dir(&self) -> Result<PathBuf, StoreError> {
        let dir = self.root.join(UPDATES);
        fs::create_dir_all(&dir).map_err(|e| io(&dir, "created", e))?;
        Ok(dir)
    }

    pub fn lock(&self) -> Result<StoreLock, StoreError> {
        let path = self.root.join(LOCK);
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&path)
        {
            Ok(file) => Ok(StoreLock { _file: file }),
            Err(error) if error.raw_os_error() == Some(SHARING_VIOLATION) => Err(StoreError::Busy),
            Err(error) => Err(io(&path, "opened", error)),
        }
    }

    /// Every run, oldest first. A damaged run file is moved aside to
    /// `runs-corrupt` instead of breaking the rest (05 §7.4).
    pub fn runs(&self) -> Result<Vec<Run>, StoreError> {
        self.runs_checked().map(|(runs, _)| runs)
    }

    /// As `runs`, and the ids of damaged run files moved aside just now.
    pub(crate) fn runs_checked(&self) -> Result<(Vec<Run>, Vec<String>), StoreError> {
        let dir = self.runs_dir();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Vec::new(), Vec::new()))
            }
            Err(error) => return Err(io(&dir, "read", error)),
        };
        let mut runs = Vec::new();
        let mut quarantined = Vec::new();
        for entry in entries {
            let path = entry.map_err(|e| io(&dir, "read", e))?.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"))
            else {
                continue;
            };
            if !valid_run_id(id) {
                continue;
            }
            match read_run(&path) {
                Ok(run) => runs.push(run),
                Err(StoreError::Corrupt { .. }) => match self.quarantine_run(&path, id) {
                    Ok(()) => {
                        log::warn!(
                            "store: damaged run file {id} was moved to {RUNS_CORRUPT} and left out"
                        );
                        quarantined.push(id.to_owned());
                    }
                    Err(error) => {
                        log::error!(
                            "store: damaged run file {} could not be moved aside: {error}",
                            path.display()
                        );
                    }
                },
                Err(error) => return Err(error),
            }
        }
        runs.sort_by(|a, b| a.id.cmp(&b.id));
        quarantined.sort();
        Ok((runs, quarantined))
    }

    fn quarantine_run(&self, path: &Path, id: &str) -> Result<(), StoreError> {
        let dir = self.root.join(RUNS_CORRUPT);
        fs::create_dir_all(&dir).map_err(|e| io(&dir, "created", e))?;
        let mut target = dir.join(format!("{id}.json"));
        let mut suffix = 1;
        while target.exists() {
            target = dir.join(format!("{id}-{suffix}.json"));
            suffix += 1;
        }
        fs::rename(path, &target).map_err(|e| io(path, "moved aside", e))
    }

    pub fn run(&self, id: &str) -> Result<Option<Run>, StoreError> {
        if !valid_run_id(id) {
            return Ok(None);
        }
        let path = self.runs_dir().join(format!("{id}.json"));
        if !path.exists() {
            return Ok(None);
        }
        read_run(&path).map(Some)
    }

    /// Writes the run and flushes it to the disk. Used at the states that
    /// matter: before anything is written, and when the run ends.
    pub fn save_run(&self, run: &Run) -> Result<(), StoreError> {
        write_json_to(&run_path(&self.runs_dir(), &run.id), run, true)
    }

    /// As `save_run`, for the saves between two changes: the file is replaced
    /// whole, so a crash never leaves half a run, but a power cut may lose
    /// the newest save. The next save covers it.
    pub fn save_run_quick(&self, run: &Run) -> Result<(), StoreError> {
        write_json_to(&run_path(&self.runs_dir(), &run.id), run, false)
    }

    fn cleanups_dir(&self) -> PathBuf {
        self.root.join(CLEANUPS)
    }

    /// Every cleanup and drive optimization (16 F6), oldest first.
    pub fn cleanups(&self) -> Result<Vec<CleanupRecord>, StoreError> {
        let dir = self.cleanups_dir();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io(&dir, "read", error)),
        };
        let mut records = Vec::new();
        for entry in entries {
            let path = entry.map_err(|e| io(&dir, "read", e))?.path();
            let valid = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"))
                .is_some_and(valid_run_id);
            if valid {
                records.push(read_json::<CleanupRecord>(&path)?);
            }
        }
        records.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(records)
    }

    /// The ids of the stored cleanups; only the file names are needed to
    /// pick a new unique id.
    pub(crate) fn cleanup_ids(&self) -> Result<BTreeSet<String>, StoreError> {
        let dir = self.cleanups_dir();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(BTreeSet::new())
            }
            Err(error) => return Err(io(&dir, "read", error)),
        };
        let mut ids = BTreeSet::new();
        for entry in entries {
            let path = entry.map_err(|e| io(&dir, "read", e))?.path();
            if let Some(id) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".json"))
                .filter(|id| valid_run_id(id))
            {
                ids.insert(id.to_owned());
            }
        }
        Ok(ids)
    }

    pub fn save_cleanup(&self, record: &CleanupRecord) -> Result<(), StoreError> {
        let dir = self.cleanups_dir();
        fs::create_dir_all(&dir).map_err(|e| io(&dir, "created", e))?;
        write_json(&dir.join(format!("{}.json", record.id)), record)
    }

    pub fn preferences(&self) -> Result<Preferences, StoreError> {
        let path = self.root.join(PREFERENCES);
        if !path.exists() {
            return Ok(Preferences::default());
        }
        read_json(&path)
    }

    pub fn save_preferences(&self, preferences: &Preferences) -> Result<(), StoreError> {
        write_json(&self.root.join(PREFERENCES), preferences)
    }

    pub(crate) fn clock_state(&self) -> Result<ClockState, StoreError> {
        let path = self.root.join(CLOCKS);
        if !path.exists() {
            return Ok(ClockState::default());
        }
        read_json(&path)
    }

    pub(crate) fn save_clock_state(&self, state: &ClockState) -> Result<(), StoreError> {
        write_json(&self.root.join(CLOCKS), state)
    }

    /// Reads, validates/updates and writes `preferences.json` once under the
    /// machine-wide lock. Any error before the write leaves the file untouched.
    pub fn update_preferences<E>(
        &self,
        update: impl FnOnce(&mut Preferences) -> Result<(), E>,
    ) -> Result<Preferences, E>
    where
        E: From<StoreError>,
    {
        let _lock = self.lock()?;
        let mut preferences = self.preferences()?;
        let before = preferences.clone();
        update(&mut preferences)?;
        if preferences != before {
            self.save_preferences(&preferences)?;
        }
        Ok(preferences)
    }
}

fn run_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, StoreError> {
    let text = fs::read_to_string(path).map_err(|e| io(path, "read", e))?;
    serde_json::from_str(&text).map_err(|e| StoreError::Corrupt {
        path: path.display().to_string(),
        message: e.to_string(),
    })
}

/// A run, from the parse cache when the file has not changed since last time.
fn read_run(path: &Path) -> Result<Run, StoreError> {
    let metadata = fs::metadata(path).map_err(|e| io(path, "read", e))?;
    let (length, modified) = (metadata.len(), metadata.modified().ok());
    let key = path.display().to_string();
    if let Some(entry) = lock(parsed()).get(&key) {
        if entry.length == length && entry.modified == modified {
            return Ok(entry.run.clone());
        }
    }
    let run = read_json::<Run>(path)?;
    let mut cache = lock(parsed());
    if cache.len() >= PARSED_LIMIT {
        cache.clear();
    }
    cache.insert(
        key,
        Parsed {
            length,
            modified,
            run: run.clone(),
        },
    );
    Ok(run)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<(), StoreError> {
    write_json_to(path, value, true)
}

fn write_json_to(path: &Path, value: &impl Serialize, durable: bool) -> Result<(), StoreError> {
    // Compact: the file is read by this program, never by a person.
    let text = serde_json::to_vec(value).map_err(|e| io(path, "serialised", e))?;
    write_atomic_with(path, &text, durable)
}

/// The previous version stays until the new one is whole (05 §7.4).
/// `durable` adds a flush, which a save between two changes does not need.
pub(crate) fn write_atomic_with(
    path: &Path,
    bytes: &[u8],
    durable: bool,
) -> Result<(), StoreError> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let mut file = File::create(&temporary).map_err(|e| io(&temporary, "created", e))?;
    file.write_all(bytes)
        .map_err(|e| io(&temporary, "written", e))?;
    if durable {
        file.sync_all().map_err(|e| io(&temporary, "written", e))?;
    }
    drop(file);
    fs::rename(&temporary, path).map_err(|e| io(path, "replaced", e))?;
    #[cfg(test)]
    lock(save_log()).push((path.to_path_buf(), durable));
    Ok(())
}

#[cfg(test)]
fn save_log() -> &'static Mutex<Vec<(PathBuf, bool)>> {
    static LOG: OnceLock<Mutex<Vec<(PathBuf, bool)>>> = OnceLock::new();
    LOG.get_or_init(Default::default)
}

#[cfg(test)]
impl Store {
    /// Every atomic write under this store since it was last cleared:
    /// the path and whether it was flushed.
    pub(crate) fn saves(&self) -> Vec<(PathBuf, bool)> {
        lock(save_log())
            .iter()
            .filter(|(path, _)| path.starts_with(&self.root))
            .cloned()
            .collect()
    }

    pub(crate) fn clear_saves(&self) {
        lock(save_log()).retain(|(path, _)| !path.starts_with(&self.root));
    }
}
