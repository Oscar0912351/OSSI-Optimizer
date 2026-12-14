//! What the shell keeps between commands. The engine owns everything about
//! the system; this is only the latest scan and the handles to cancel the
//! task that runs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ossi_engine::autostart::AutostartList;
use ossi_engine::catalog::Catalog;
use ossi_engine::cleanup::CleanupScan;
use ossi_engine::measure::{Cancel, Measurement};
use ossi_engine::scan::ScanResult;

use crate::error::CommandError;

/// A before-apply idle baseline bound to the exact scan and plan revision it
/// was taken for (E3). Never attached to a different scan or plan revision.
#[derive(Debug, Clone)]
pub struct BeforeBaseline {
    pub scan_id: String,
    pub revision: String,
    pub measurement: Measurement,
}

/// Opening the Startup tab again within this window reuses the list it read
/// before; the Refresh button always reads again.
const AUTOSTART_TTL: Duration = Duration::from_secs(60);

/// The Cleanup estimates are estimates, and Windows reports them from its own
/// cache. Reusing them briefly keeps a tab switch from walking the drive.
const CLEANUP_TTL: Duration = Duration::from_secs(300);

struct CachedAutostart {
    at: Instant,
    list: AutostartList,
}

struct CachedCleanup {
    at: Instant,
    scan: CleanupScan,
    /// Categories that ran since the scan; their numbers changed.
    stale: Vec<String>,
}

pub struct AppState {
    pub catalog: Catalog,
    /// The scan plans are built from and apply uses (04 §12).
    scan: Mutex<Option<ScanResult>>,
    /// The before measurement, bound to scan_id + plan revision.
    before: Mutex<Option<BeforeBaseline>>,
    measure_cancel: Mutex<Option<Cancel>>,
    apply_cancel: Mutex<Option<Cancel>>,
    cleanup_cancel: Mutex<Option<Cancel>>,
    /// One scan, apply, undo or confirmation at a time.
    busy: AtomicBool,
    /// Whether an apply runs, so closing the window asks first (05 §7.4).
    applying: AtomicBool,
    /// Whether a measurement runs; the update check waits for it (06 §4).
    measuring: AtomicBool,
    /// The run id the one-time task started the app with (05 §8.2).
    launch_run: Mutex<Option<String>>,
    /// The last Startup list, so a tab switch does not read the disk again.
    autostart: Mutex<Option<CachedAutostart>>,
    /// The last Cleanup scan, so a tab switch does not walk the drive again.
    cleanup: Mutex<Option<CachedCleanup>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Held while a task runs; frees the slot when dropped, also on panic.
pub struct Task<'a> {
    state: &'a AppState,
    applying: bool,
}

impl Drop for Task<'_> {
    fn drop(&mut self) {
        if self.applying {
            self.state.applying.store(false, Ordering::SeqCst);
        }
        self.state.busy.store(false, Ordering::SeqCst);
    }
}

/// Held while a measurement runs; cleared when dropped, also on panic.
pub struct Measuring<'a>(&'a AppState);

impl Drop for Measuring<'_> {
    fn drop(&mut self) {
        self.0.measuring.store(false, Ordering::SeqCst);
    }
}

impl AppState {
    pub fn new(catalog: Catalog, launch_run: Option<String>) -> Self {
        Self {
            catalog,
            scan: Mutex::new(None),
            before: Mutex::new(None),
            measure_cancel: Mutex::new(None),
            apply_cancel: Mutex::new(None),
            cleanup_cancel: Mutex::new(None),
            busy: AtomicBool::new(false),
            applying: AtomicBool::new(false),
            measuring: AtomicBool::new(false),
            launch_run: Mutex::new(launch_run),
            autostart: Mutex::new(None),
            cleanup: Mutex::new(None),
        }
    }

    /// The Startup list read less than a minute ago, unless `force` asks for
    /// a fresh read (the Refresh button).
    pub fn autostart(&self, force: bool) -> Option<AutostartList> {
        let mut cache = lock(&self.autostart);
        match cache.as_ref() {
            Some(entry) if !force && entry.at.elapsed() < AUTOSTART_TTL => Some(entry.list.clone()),
            _ => {
                *cache = None;
                None
            }
        }
    }

    /// A change was made, so the next read must not reuse the list.
    pub fn forget_autostart(&self) {
        *lock(&self.autostart) = None;
    }

    pub fn set_autostart(&self, list: AutostartList) {
        *lock(&self.autostart) = Some(CachedAutostart {
            at: Instant::now(),
            list,
        });
    }

    /// The Cleanup scan to reuse: the cached one, or `None` when it is old,
    /// `force` asks for a fresh read, or categories ran since it was taken.
    /// A scan with only a few categories changed is re-measured for those.
    pub fn cleanup(&self, force: bool) -> CleanupChoice {
        let mut cache = lock(&self.cleanup);
        let Some(entry) = cache.as_ref() else {
            return CleanupChoice::Scan;
        };
        if force || entry.at.elapsed() >= CLEANUP_TTL {
            *cache = None;
            return CleanupChoice::Scan;
        }
        if entry.stale.is_empty() {
            return CleanupChoice::Reuse(entry.scan.clone());
        }
        CleanupChoice::Remeasure {
            scan: entry.scan.clone(),
            ids: entry.stale.clone(),
        }
    }

    pub fn set_cleanup(&self, scan: CleanupScan) {
        *lock(&self.cleanup) = Some(CachedCleanup {
            at: Instant::now(),
            scan,
            stale: Vec::new(),
        });
    }

    /// The categories a cleanup ran, so their numbers are measured again the
    /// next time the list is shown.
    pub fn cleanup_ran(&self, ids: &[String]) {
        if let Some(entry) = lock(&self.cleanup).as_mut() {
            for id in ids {
                if !entry.stale.contains(id) {
                    entry.stale.push(id.clone());
                }
            }
        }
    }

    /// A drive optimization changed only the free space.
    pub fn cleanup_freed(&self, free: Option<u64>) {
        if let Some(free) = free {
            if let Some(entry) = lock(&self.cleanup).as_mut() {
                entry.scan.drive.free_bytes = Some(free);
            }
        }
    }

    pub fn begin(&self) -> Result<Task<'_>, CommandError> {
        self.busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| CommandError::TaskRunning)?;
        Ok(Task {
            state: self,
            applying: false,
        })
    }

    pub fn begin_apply(&self) -> Result<Task<'_>, CommandError> {
        let mut task = self.begin()?;
        self.applying.store(true, Ordering::SeqCst);
        task.applying = true;
        Ok(task)
    }

    pub fn is_applying(&self) -> bool {
        self.applying.load(Ordering::SeqCst)
    }

    /// A task or a measurement runs, so background work waits.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) || self.measuring.load(Ordering::SeqCst)
    }

    /// Held while a measurement runs.
    pub fn measuring(&self) -> Measuring<'_> {
        self.measuring.store(true, Ordering::SeqCst);
        Measuring(self)
    }

    pub fn scan(&self) -> Option<ScanResult> {
        lock(&self.scan).clone()
    }

    pub fn set_scan(&self, scan: ScanResult) {
        *lock(&self.scan) = Some(scan);
        *lock(&self.before) = None;
    }

    pub fn set_before(&self, baseline: Option<BeforeBaseline>) {
        *lock(&self.before) = baseline;
    }

    /// Consumes the stored before baseline only when it matches both the
    /// active scan identity and the approved plan revision.
    pub fn take_before_for(&self, scan_id: &str, revision: &str) -> Option<Measurement> {
        let baseline = lock(&self.before).take()?;
        if baseline.scan_id == scan_id && baseline.revision == revision {
            Some(baseline.measurement)
        } else {
            log::warn!(
                "apply: discarding before baseline from scan {} / rev {} (expected {} / {})",
                baseline.scan_id,
                baseline.revision,
                scan_id,
                revision
            );
            None
        }
    }

    pub fn measure_cancel(&self) -> Cancel {
        let cancel = Cancel::new();
        *lock(&self.measure_cancel) = Some(cancel.clone());
        cancel
    }

    pub fn cancel_measure(&self) {
        if let Some(cancel) = lock(&self.measure_cancel).as_ref() {
            cancel.cancel();
        }
    }

    pub fn apply_cancel(&self) -> Cancel {
        let cancel = Cancel::new();
        *lock(&self.apply_cancel) = Some(cancel.clone());
        cancel
    }

    pub fn cancel_apply(&self) {
        if let Some(cancel) = lock(&self.apply_cancel).as_ref() {
            cancel.cancel();
        }
    }

    pub fn cleanup_cancel(&self) -> Cancel {
        let cancel = Cancel::new();
        *lock(&self.cleanup_cancel) = Some(cancel.clone());
        cancel
    }

    pub fn cancel_cleanup(&self) {
        if let Some(cancel) = lock(&self.cleanup_cancel).as_ref() {
            cancel.cancel();
        }
    }

    pub fn set_launch_run(&self, run: Option<String>) {
        *lock(&self.launch_run) = run;
    }

    pub fn take_launch_run(&self) -> Option<String> {
        lock(&self.launch_run).take()
    }
}

/// What `cleanup_scan` should do with what it already has.
pub enum CleanupChoice {
    /// Measure the whole list.
    Scan,
    /// Hand back the scan as it was read.
    Reuse(CleanupScan),
    /// Measure these categories again and keep the rest.
    Remeasure { scan: CleanupScan, ids: Vec<String> },
}

/// The run id after `--resume`, the only argument the app accepts
/// (05 §8.2). Whether the run exists is checked before it is used.
pub fn resume_arg<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--resume" {
            return args.next();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn resume_arg_is_the_value_after_the_flag() {
        assert_eq!(
            resume_arg(args(&["app.exe", "--resume", "20261206-0049"])),
            Some("20261206-0049".into())
        );
        assert_eq!(resume_arg(args(&["app.exe"])), None);
        assert_eq!(resume_arg(args(&["app.exe", "--resume"])), None);
    }

    #[test]
    fn only_one_task_at_a_time() {
        let Ok(catalog) = Catalog::embedded() else {
            panic!("the embedded catalogue is valid");
        };
        let state = AppState::new(catalog, None);
        let first = state.begin_apply();
        assert!(first.is_ok());
        assert!(state.is_applying());
        assert!(matches!(state.begin(), Err(CommandError::TaskRunning)));
        drop(first);
        assert!(!state.is_applying());
        assert!(state.begin().is_ok());
    }

    fn sample_before() -> Measurement {
        let json = r#"{
            "phase": "before",
            "started_at": "2026-12-13T10:00:00Z",
            "conditions": {
                "power_source": { "known": "ac" },
                "uptime_s": { "known": 600 },
                "samples_total": 30,
                "samples_discarded": 0
            },
            "status": "ok",
            "metrics": [],
            "boot": { "unknown": "skipped" }
        }"#;
        match serde_json::from_str(json) {
            Ok(m) => m,
            Err(e) => panic!("sample measurement must parse: {e}"),
        }
    }

    #[test]
    fn before_baseline_matches_scan_and_revision_only() {
        let Ok(catalog) = Catalog::embedded() else {
            panic!("the embedded catalogue is valid");
        };
        let state = AppState::new(catalog, None);

        state.set_before(Some(BeforeBaseline {
            scan_id: "scan-1".into(),
            revision: "rev-a".into(),
            measurement: sample_before(),
        }));
        assert!(state.take_before_for("scan-1", "rev-a").is_some());
        assert!(state.take_before_for("scan-1", "rev-a").is_none());

        // Mismatched revision is discarded and never reused.
        state.set_before(Some(BeforeBaseline {
            scan_id: "scan-1".into(),
            revision: "rev-a".into(),
            measurement: sample_before(),
        }));
        assert!(state.take_before_for("scan-1", "rev-b").is_none());
        assert!(state.take_before_for("scan-1", "rev-a").is_none());

        // Mismatched scan_id is discarded and never reused.
        state.set_before(Some(BeforeBaseline {
            scan_id: "scan-1".into(),
            revision: "rev-a".into(),
            measurement: sample_before(),
        }));
        assert!(state.take_before_for("scan-2", "rev-a").is_none());
    }
}
