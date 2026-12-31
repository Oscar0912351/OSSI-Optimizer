//! A run (05 §12): what one `apply` did, with the snapshot of every value it
//! changed. Runs are the only record of ownership (05 §5.2) and are never
//! deleted automatically (01 §4).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::catalog::ops::Hive;
use crate::catalog::{OpValue, Target};
use crate::measure::Measurement;
use crate::planner::PlanKind;
use crate::profile::UnknownReason;

/// Raised when the stored form of a run changes.
pub const RUN_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Run {
    /// Sortable by time: the start in nanoseconds since 1970, as 16 hex digits.
    pub id: String,
    pub schema: u32,
    pub plan: PlanKind,
    pub scan_id: String,
    pub catalog_version: u32,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub finished_at: Option<OffsetDateTime>,
    pub state: RunState,
    /// `None` until the run has tried to create one (05 §4).
    pub restore_point: Option<RestorePoint>,
    /// In the order they are applied (05 §6).
    pub items: Vec<RunItem>,
    #[serde(default)]
    pub measurements: Measurements,
    /// Undo is written into the run it undoes (05 §12).
    #[serde(default)]
    pub undo: Vec<UndoRecord>,
    /// When the run was read again after the restart it waited for
    /// (05 §8.3).
    #[serde(default, with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub confirmed_at: Option<OffsetDateTime>,
    /// The one-time task that opens the app after the restart (05 §8.2).
    #[serde(default)]
    pub reopen: Option<Reopen>,
}

/// The one-time task after a restart (B31, 05 §8.2) and why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Reopen {
    pub state: ReopenState,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub at: OffsetDateTime,
    /// The task deletes itself then, whether it ran or not.
    #[serde(with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub expires_at: Option<OffsetDateTime>,
    /// For logs and support.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum ReopenState {
    /// The task waits for the user's next sign-in.
    Scheduled,
    /// The user turned it off before restarting.
    TurnedOff,
    /// Ordinary users can change the app's file, so the task would start
    /// their file elevated. Not created.
    UnsafeLocation,
    /// UAC was approved with another account than the signed-in user's. The
    /// task cannot start elevated for that user. Not created.
    OtherAccount,
    /// Windows refused to create or remove the task.
    Failed,
    /// Removed after the restart, or because the run was undone.
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Applying,
    PendingReboot,
    Completed,
    /// The app stopped in the middle; cleaned up at the next start (05 §7.4).
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RestorePoint {
    pub outcome: RestoreOutcome,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub sequence: Option<i64>,
    #[serde(with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub created_at: Option<OffsetDateTime>,
    /// Windows' error code for `Disabled` and `Failed`.
    pub code: Option<u32>,
    /// How long Windows took to answer; it counts towards the one minute
    /// (05 §4).
    #[serde(default)]
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum RestoreOutcome {
    Created,
    /// Windows returned a point from the last 24 hours instead (05 §4).
    Reused,
    /// System Protection is off.
    Disabled,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Measurements {
    pub before: Option<Measurement>,
    pub after: Option<Measurement>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RunItem {
    pub tweak: String,
    /// 1 reversible, 2 long-running, 3 irreversible (05 §6).
    pub phase: u8,
    pub status: ItemStatus,
    pub snapshot: Option<Snapshot>,
    pub error: Option<OpError>,
}

/// 05 §7.2. `Pending` and `Writing` only exist while the run is going:
/// `Writing` with a snapshot is what cleanup after an interruption looks for
/// (05 §7.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Pending,
    Writing,
    Applied,
    PendingReboot,
    PendingSignOut,
    InProgress,
    Failed,
    FailedNotRestored,
    Skipped(SkipCause),
    Cancelled,
    /// Stood as written after applying, but something else changed it back
    /// (05 §8.3). What still stands is owned and can be undone.
    Reverted,
    /// Still written after the restart, but the scan shows it does not work,
    /// for example VBS still runs (05 §7.2, `effective_when`).
    NotEffective,
}

impl RunItem {
    /// Whether this item still waits for confirmation: its status is pending
    /// and it still owns at least one operation from its snapshot.
    /// Operations released by an undo record are no longer owned (05 §5.2).
    pub(crate) fn is_waiting(&self, run: &Run) -> bool {
        if !self.status.is_pending() {
            return false;
        }
        match &self.snapshot {
            Some(snapshot) => {
                snapshot.ops.is_empty()
                    || (0..snapshot.ops.len()).any(|op| {
                        !run.undo.iter().any(|record| {
                            record.tweak == self.tweak && record.released.contains(&op)
                        })
                    })
            }
            None => true,
        }
    }
}

impl ItemStatus {
    /// Statuses where the app has written and owns what it wrote (05 §5.2).
    pub fn owns(&self) -> bool {
        matches!(
            self,
            ItemStatus::Applied
                | ItemStatus::PendingReboot
                | ItemStatus::PendingSignOut
                | ItemStatus::InProgress
                | ItemStatus::Reverted
                | ItemStatus::NotEffective
        )
    }

    /// Written, but not yet confirmed to work (05 §7.2).
    pub fn is_pending(&self) -> bool {
        matches!(
            self,
            ItemStatus::PendingReboot | ItemStatus::PendingSignOut | ItemStatus::InProgress
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum SkipCause {
    AlreadySet,
    Unknown(UnknownReason),
    /// A tweak it requires failed or was skipped (05 §7.3).
    RequiresFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Snapshot {
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub taken_at: OffsetDateTime,
    pub ops: Vec<OpSnapshot>,
}

/// One expanded operation before it was written (05 §5.1). The place to
/// restore always comes from the catalogue; `target` only narrows it to the
/// instance (05 §11) and is checked against the catalogue before use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct OpSnapshot {
    /// Index into the tweak's operations in the catalogue.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub op: usize,
    /// The operation's type when the snapshot was taken (05 §5.3).
    pub kind: String,
    pub target: Target,
    /// The raw value, as restore writes it back.
    pub before: OpValue,
    pub written: OpValue,
    /// What the write creates, removed again by restore.
    pub created: Vec<Created>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Created {
    RegistryKey { hive: Hive, key: String },
    PowerScheme { guid: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct OpError {
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub op: usize,
    pub phase: OpPhase,
    /// Windows' error code, 0 when there is none.
    pub code: u32,
    pub reason: FailReason,
    /// For logs and support.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum OpPhase {
    Write,
    Verify,
    Restore,
}

/// The readable reasons in 05 §7.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    AccessDenied,
    NotFound,
    WrittenBack,
    Timeout,
    Interrupted,
    /// The value could not be read before or after writing.
    Unreadable,
    /// The tweak's operations are not the ones in the snapshot (05 §5.3).
    CatalogChanged,
    NotRestorable,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct UndoRecord {
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub at: OffsetDateTime,
    pub tweak: String,
    pub status: UndoStatus,
    /// The snapshot operations the app no longer owns after this record.
    #[cfg_attr(feature = "specta", specta(type = Vec<specta_typescript::Number>))]
    pub released: Vec<usize>,
    pub error: Option<OpError>,
    /// The app turned it off by itself: the graphics driver crashed, or the
    /// PC went down hard, while it was on (`crate::clocks`).
    #[serde(default)]
    pub after_crash: bool,
}

/// 05 §10.2, plus `ChangedByOthers` for ownership closed by a later run
/// (05 §5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum UndoStatus {
    Restored,
    RestoredPendingReboot,
    Drifted,
    NotRestorable,
    Failed,
    ChangedByOthers,
}

/// One line in the history (01 §6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RunSummary {
    pub id: String,
    pub plan: PlanKind,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub started_at: OffsetDateTime,
    pub state: RunState,
    pub applied: u32,
    pub pending: u32,
    pub failed: u32,
    pub skipped: u32,
    pub reverted: u32,
    pub not_effective: u32,
    pub undone: u32,
    pub restore_point: Option<RestoreOutcome>,
}

impl Run {
    /// Whether the run still waits for Windows to finish (05 §3, §8.3):
    /// at least one pending item still owns what it wrote.
    pub fn is_waiting(&self) -> bool {
        self.items.iter().any(|item| item.is_waiting(self))
    }

    /// Whether the run waits for a restart specifically (05 §8.2).
    pub fn needs_restart(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.status == ItemStatus::PendingReboot && item.is_waiting(self))
    }

    pub fn summary(&self) -> RunSummary {
        let count =
            |f: fn(&ItemStatus) -> bool| self.items.iter().filter(|i| f(&i.status)).count() as u32;
        RunSummary {
            id: self.id.clone(),
            plan: self.plan,
            started_at: self.started_at,
            state: self.state,
            applied: count(|s| *s == ItemStatus::Applied),
            pending: self.items.iter().filter(|i| i.is_waiting(self)).count() as u32,
            failed: count(|s| matches!(s, ItemStatus::Failed | ItemStatus::FailedNotRestored)),
            skipped: count(|s| matches!(s, ItemStatus::Skipped(_) | ItemStatus::Cancelled)),
            reverted: count(|s| *s == ItemStatus::Reverted),
            not_effective: count(|s| *s == ItemStatus::NotEffective),
            undone: self
                .undo
                .iter()
                .filter(|u| {
                    matches!(
                        u.status,
                        UndoStatus::Restored | UndoStatus::RestoredPendingReboot
                    )
                })
                .count() as u32,
            restore_point: self.restore_point.as_ref().map(|p| p.outcome),
        }
    }
}

/// A run id is 16 lower-case hex digits; anything else is never used as a
/// file name.
pub fn valid_run_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn new_run_id(now: OffsetDateTime) -> String {
    format!("{:016x}", next_id_value(now))
}

/// A sortable 16-hex id based on the start time, never behind the previous
/// id in this process, so two runs in the same nanosecond or a clock set
/// back still get increasing ids.
fn next_id_value(now: OffsetDateTime) -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let time = u64::try_from(now.unix_timestamp_nanos().max(0)).unwrap_or(u64::MAX);
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let next = if last >= time {
            last.saturating_add(1).max(time)
        } else {
            time
        };
        if next == last {
            return next;
        }
        match LAST.compare_exchange_weak(last, next, Ordering::SeqCst, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(actual) => last = actual,
        }
    }
}

pub(crate) fn new_run_id_not_in(now: OffsetDateTime, taken: &BTreeSet<String>) -> String {
    loop {
        let id = new_run_id(now);
        if !taken.contains(&id) {
            return id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use time::Duration;

    #[test]
    fn run_ids_stay_increasing_within_one_nanosecond_and_when_the_clock_goes_back() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1_700_000_000);
        let first = new_run_id(now);
        let second = new_run_id(now);
        assert!(valid_run_id(&first));
        assert!(valid_run_id(&second));
        assert!(first < second, "{first} should be before {second}");
        let earlier = new_run_id(now - Duration::hours(1));
        assert!(earlier > second, "{earlier} should not go backwards");
    }

    #[test]
    fn a_new_id_skips_ids_that_are_already_taken() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::seconds(1_700_000_000);
        let first = new_run_id_not_in(now, &BTreeSet::new());
        let taken: BTreeSet<String> = [first.clone()].into_iter().collect();
        let second = new_run_id_not_in(now, &taken);
        assert!(first < second);
        assert!(!taken.contains(&second));
    }
}
