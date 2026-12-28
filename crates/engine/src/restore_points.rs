//! The Restore tab (17): Windows' restore points on the system drive,
//! whether System Protection is on and how much space the points use, and
//! creating and deleting points.
//!
//! Creating and deleting are the user's own choice, like a switch in the
//! Startup tab: no run in History (17 §6). Both hold the data folder's lock
//! and are read back. The app never turns System Protection on, never
//! changes how often Windows creates points (B32) and never starts a
//! restore itself (05 §4).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

use crate::apply::RestorePoints;
use crate::measure::Cancel;
use crate::ops::WindowsRestorePoints;
use crate::profile::{storage, ProbeResult, UnknownReason};
use crate::run::{RestoreOutcome, RestorePoint};
use crate::store::{Store, StoreError};
use crate::sys::registry::{self, RegValue};
use crate::sys::restore;
use crate::sys::wmi::Wmi;

const RESTORE: &str = r"ROOT\default";
const CIMV2: &str = r"ROOT\cimv2";
/// The volumes System Protection watches (17 §2).
const CLIENTS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\SPP\Clients";
const CLIENTS_VALUE: &str = "{09F7EDC5-294E-4180-AF6A-FB0E6A0E9513}";
const POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows NT\SystemRestore";
/// The longest name the tab accepts (17 §3).
pub const NAME_MAX: usize = 64;
/// What Apply's points are called start with this (05 §4).
const OWN_PREFIX: &str = "OSSI Optimizer";
/// Windows answers before its list has the change: a new point is listed
/// once its shadow copy is done, which took tens of seconds on 26H2 (17 §3).
const SETTLE: Duration = Duration::from_secs(90);
const SETTLE_STEP: Duration = Duration::from_secs(2);

/// Whether System Protection is on for the system drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum SystemProtection {
    On,
    Off,
    /// Turned off by a group policy (`DisableSR`).
    OffByPolicy,
    /// Could not be read.
    Unknown,
}

/// What made the point, from `RestorePointType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum PointKind {
    Install,
    Uninstall,
    Restore,
    Checkpoint,
    Driver,
    Settings,
    Cancelled,
    Backup,
    Update,
    Other,
}

impl PointKind {
    fn from_type(kind: Option<u32>) -> Self {
        match kind {
            Some(0) => Self::Install,
            Some(1) => Self::Uninstall,
            Some(6) => Self::Restore,
            Some(7) => Self::Checkpoint,
            Some(10) => Self::Driver,
            Some(12) => Self::Settings,
            Some(13) => Self::Cancelled,
            Some(14) => Self::Backup,
            Some(18) => Self::Update,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct WindowsPoint {
    pub sequence: u32,
    pub name: String,
    pub kind: PointKind,
    #[serde(with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub created_at: Option<OffsetDateTime>,
    /// The run that created it before applying (05 §4).
    pub run: Option<String>,
    /// Created by OSSI Optimizer: before a run, or from this tab.
    pub by_ossi: bool,
}

/// The space the points use on the system drive (`Win32_ShadowStorage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PointSpace {
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub used_bytes: u64,
    /// `None`: no limit.
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RestorePointList {
    /// The system drive, `C:`.
    pub drive: String,
    pub protection: SystemProtection,
    /// `None` when it could not be read or System Protection has no storage.
    pub space: Option<PointSpace>,
    /// Newest first.
    pub points: Vec<WindowsPoint>,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub read_at: OffsetDateTime,
}

/// What creating a point did, and the list read back after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct CreatedPoint {
    pub point: RestorePoint,
    pub list: RestorePointList,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum RestorePointError {
    #[error("the restore points could not be read: {reason}")]
    Unreadable { reason: UnknownReason },
    #[error("a name needs 1 to {NAME_MAX} characters without control characters")]
    InvalidName,
    #[error("restore point {sequence} no longer exists")]
    NotFound { sequence: u32 },
    #[error("restore point {sequence} could not be deleted ({code:#010x})")]
    Remove { sequence: u32, code: u32 },
    #[error("restore point {sequence} was not confirmed when read back")]
    NotVerified { sequence: u32 },
    #[error("the restore point change was cancelled")]
    Cancelled,
    #[error("{store}")]
    Store { store: StoreError },
}

impl From<UnknownReason> for RestorePointError {
    fn from(reason: UnknownReason) -> Self {
        Self::Unreadable { reason }
    }
}

impl From<StoreError> for RestorePointError {
    fn from(store: StoreError) -> Self {
        Self::Store { store }
    }
}

/// The name as it is given to Windows: trimmed, 1–64 characters.
pub fn valid_name(name: &str) -> Result<String, RestorePointError> {
    let name = name.trim();
    let length = name.chars().count();
    if length == 0 || length > NAME_MAX || name.chars().any(char::is_control) {
        return Err(RestorePointError::InvalidName);
    }
    Ok(name.to_owned())
}

/// The GUID in `\\?\Volume{…}\`, lower case.
fn volume_guid(device_id: &str) -> Option<String> {
    let start = device_id.find('{')?;
    let end = start + device_id[start..].find('}')?;
    Some(device_id[start..=end].to_ascii_lowercase())
}

fn watches(clients: &[String], guid: &str) -> bool {
    clients
        .iter()
        .any(|c| c.to_ascii_lowercase().contains(guid))
}

/// `MaxSpace` is 2^64−1 when there is no limit.
fn limit(max: Option<u64>) -> Option<u64> {
    max.filter(|&m| m != u64::MAX)
}

fn system_volume(wmi: &Wmi, drive: &str) -> ProbeResult<Option<String>> {
    let rows = wmi.query(
        CIMV2,
        &format!("SELECT DeviceID FROM Win32_Volume WHERE DriveLetter = '{drive}'"),
    )?;
    let mut guid = None;
    for row in rows {
        guid = row.string("DeviceID")?.as_deref().and_then(volume_guid);
    }
    Ok(guid)
}

fn protection(guid: Option<&str>) -> ProbeResult<SystemProtection> {
    if registry::read_dword(HKEY_LOCAL_MACHINE, POLICY, "DisableSR")? == Some(1) {
        return Ok(SystemProtection::OffByPolicy);
    }
    let Some(guid) = guid else {
        return Ok(SystemProtection::Unknown);
    };
    Ok(
        match registry::read_value(HKEY_LOCAL_MACHINE, CLIENTS, CLIENTS_VALUE)? {
            Some(RegValue::MultiString(clients)) if watches(&clients, guid) => SystemProtection::On,
            Some(RegValue::MultiString(_)) | None => SystemProtection::Off,
            Some(_) => SystemProtection::Unknown,
        },
    )
}

fn space(wmi: &Wmi, guid: &str) -> ProbeResult<Option<PointSpace>> {
    let rows = wmi.query(
        CIMV2,
        "SELECT UsedSpace, MaxSpace, Volume FROM Win32_ShadowStorage",
    )?;
    let number = |text: Option<String>| text.and_then(|t| t.trim().parse::<u64>().ok());
    for row in rows {
        let volume = row.string("Volume")?.unwrap_or_default();
        if !volume.to_ascii_lowercase().contains(guid) {
            continue;
        }
        let Some(used_bytes) = number(row.string("UsedSpace")?) else {
            continue;
        };
        return Ok(Some(PointSpace {
            used_bytes,
            max_bytes: limit(number(row.string("MaxSpace")?)),
        }));
    }
    Ok(None)
}

/// Every point Windows lists, newest first.
fn points(wmi: &Wmi, runs: &HashMap<i64, String>) -> ProbeResult<Vec<WindowsPoint>> {
    let rows = wmi.query(
        RESTORE,
        "SELECT SequenceNumber, Description, RestorePointType, CreationTime FROM SystemRestore",
    )?;
    let mut points = Vec::new();
    for row in rows {
        let Some(sequence) = row.u32("SequenceNumber")? else {
            continue;
        };
        let name = row.string("Description")?.unwrap_or_default();
        let run = runs.get(&i64::from(sequence)).cloned();
        points.push(WindowsPoint {
            sequence,
            by_ossi: run.is_some() || name.starts_with(OWN_PREFIX),
            name,
            kind: PointKind::from_type(row.u32("RestorePointType")?),
            created_at: row
                .string("CreationTime")?
                .as_deref()
                .and_then(restore::cim_time),
            run,
        });
    }
    points.sort_by_key(|p| std::cmp::Reverse(p.sequence));
    Ok(points)
}

/// The runs that created a point, by its sequence number.
fn run_points(store: Option<&Store>) -> HashMap<i64, String> {
    let Some(store) = store else {
        return HashMap::new();
    };
    match store.runs() {
        Ok(runs) => runs
            .into_iter()
            .filter_map(|run| {
                let point = run.restore_point?;
                (point.outcome == RestoreOutcome::Created).then_some((point.sequence?, run.id))
            })
            .collect(),
        Err(error) => {
            log::warn!("restore points: the runs could not be read: {error}");
            HashMap::new()
        }
    }
}

/// Reads the list. Only the points themselves are required; protection and
/// space are `Unknown` and `None` when they cannot be read.
pub fn list(store: Option<&Store>) -> Result<RestorePointList, RestorePointError> {
    let read_at = OffsetDateTime::now_utc();
    let wmi = Wmi::new()?;
    let drive = storage::system_drive().unwrap_or_else(|reason| {
        log::warn!("restore points: the system drive could not be read: {reason}");
        "C:".to_owned()
    });
    let guid = system_volume(&wmi, &drive).unwrap_or_else(|reason| {
        log::warn!("restore points: the system volume could not be read: {reason}");
        None
    });
    let protection = protection(guid.as_deref()).unwrap_or_else(|reason| {
        log::warn!("restore points: System Protection could not be read: {reason}");
        SystemProtection::Unknown
    });
    let space = guid.as_deref().and_then(|guid| {
        space(&wmi, guid).unwrap_or_else(|reason| {
            log::warn!("restore points: their space could not be read: {reason}");
            None
        })
    });
    let points = points(&wmi, &run_points(store))?;
    Ok(RestorePointList {
        drive,
        protection,
        space,
        points,
        read_at,
    })
}

/// Reads the list until `done` holds, `limit` has passed or `cancel` is
/// cancelled. Returns the last list read and whether `done` held.
fn settle_with(
    limit: Duration,
    step: Duration,
    cancel: &Cancel,
    mut read: impl FnMut() -> Result<RestorePointList, RestorePointError>,
    done: impl Fn(&RestorePointList) -> bool,
) -> Result<(RestorePointList, bool), RestorePointError> {
    let started = Instant::now();
    loop {
        if cancel.is_cancelled() {
            return Err(RestorePointError::Cancelled);
        }
        let list = read()?;
        if done(&list) {
            log::info!(
                "restore points: the list had the change after {} ms",
                started.elapsed().as_millis()
            );
            return Ok((list, true));
        }
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Ok((list, false));
        }
        if cancel.wait_until(Instant::now() + step.min(left)) {
            return Err(RestorePointError::Cancelled);
        }
    }
}

fn create_with<R: RestorePoints + ?Sized>(
    store: &Store,
    name: &str,
    windows: &mut R,
    mut read: impl FnMut() -> Result<RestorePointList, RestorePointError>,
    cancel: &Cancel,
    limit: Duration,
    step: Duration,
) -> Result<CreatedPoint, RestorePointError> {
    let name = valid_name(name)?;
    let point = {
        let _lock = store.lock()?;
        let point = windows.begin(&name);
        windows.end(&point);
        point
    };
    let list = if point.outcome == RestoreOutcome::Created {
        let sequence = point.sequence.unwrap_or_default();
        let (list, found) = settle_with(limit, step, cancel, &mut read, |list| {
            list.points
                .iter()
                .any(|p| i64::from(p.sequence) == sequence)
        })?;
        if !found {
            log::warn!("restore points: {sequence} was not in the list read back");
            return Err(RestorePointError::NotVerified {
                sequence: u32::try_from(sequence).unwrap_or_default(),
            });
        }
        list
    } else {
        read()?
    };
    log::info!(
        "restore points: create \"{name}\" answered {:?} (sequence {:?}, code {:?})",
        point.outcome,
        point.sequence,
        point.code
    );
    Ok(CreatedPoint { point, list })
}

/// Creates a point with the user's name (17 §3). Windows' 24-hour limit
/// holds: within it the outcome is `Reused`. A new point counts as created
/// only once the list read back has it.
pub fn create(
    store: &Store,
    name: &str,
    cancel: &Cancel,
) -> Result<CreatedPoint, RestorePointError> {
    let mut windows = WindowsRestorePoints;
    create_with(
        store,
        name,
        &mut windows,
        || list(Some(store)),
        cancel,
        SETTLE,
        SETTLE_STEP,
    )
}

fn delete_with(
    store: &Store,
    sequence: u32,
    mut read: impl FnMut() -> Result<RestorePointList, RestorePointError>,
    remove: impl FnOnce(u32) -> u32,
    cancel: &Cancel,
    limit: Duration,
    step: Duration,
) -> Result<RestorePointList, RestorePointError> {
    let exists = |list: &RestorePointList| list.points.iter().any(|p| p.sequence == sequence);
    {
        // The lock covers only the change itself; Windows can take up to
        // 90 s to list the point, and nobody else may be kept out that long.
        let _lock = store.lock()?;
        if !exists(&read()?) {
            return Err(RestorePointError::NotFound { sequence });
        }
        let status = remove(sequence);
        if status != ERROR_SUCCESS.0 {
            log::warn!("restore points: {sequence} could not be deleted: {status:#010x}");
            return Err(RestorePointError::Remove {
                sequence,
                code: status,
            });
        }
    }
    let (after, gone) = settle_with(limit, step, cancel, &mut read, |list| !exists(list))?;
    if !gone {
        log::warn!("restore points: {sequence} is still listed after deleting");
        return Err(RestorePointError::NotVerified { sequence });
    }
    log::info!("restore points: {sequence} deleted");
    Ok(after)
}

/// Deletes any point, Windows' own too (17 §4, F2), and returns the list
/// read back without it.
pub fn delete(
    store: &Store,
    sequence: u32,
    cancel: &Cancel,
) -> Result<RestorePointList, RestorePointError> {
    delete_with(
        store,
        sequence,
        || list(Some(store)),
        |sequence| restore::remove(sequence).0,
        cancel,
        SETTLE,
        SETTLE_STEP,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::tests::temp_store;

    #[test]
    fn a_name_is_trimmed_and_limited() {
        assert_eq!(
            valid_name("  Before drivers ").ok().as_deref(),
            Some("Before drivers")
        );
        assert_eq!(valid_name("   "), Err(RestorePointError::InvalidName));
        assert_eq!(valid_name("a\nb"), Err(RestorePointError::InvalidName));
        assert!(valid_name(&"é".repeat(NAME_MAX)).is_ok());
        assert_eq!(
            valid_name(&"x".repeat(NAME_MAX + 1)),
            Err(RestorePointError::InvalidName)
        );
    }

    #[test]
    fn protection_is_on_when_the_system_volume_is_watched() {
        let guid = volume_guid(r"\\?\Volume{A61E5D4A-E5DE-4DB0-8675-2DA901E284D4}\");
        assert_eq!(
            guid.as_deref(),
            Some("{a61e5d4a-e5de-4db0-8675-2da901e284d4}")
        );
        let clients = vec![
            r"\\?\Volume{a61e5d4a-e5de-4db0-8675-2da901e284d4}\:{09F7EDC5-294E-4180-AF6A-FB0E6A0E9513}"
                .to_owned(),
        ];
        assert!(watches(&clients, guid.as_deref().unwrap_or_default()));
        assert!(!watches(&clients, "{00000000-0000-0000-0000-000000000000}"));
        assert_eq!(volume_guid("no guid"), None);
    }

    #[test]
    fn no_limit_is_none() {
        assert_eq!(limit(Some(u64::MAX)), None);
        assert_eq!(limit(Some(10)), Some(10));
        assert_eq!(limit(None), None);
    }

    #[test]
    fn point_types_follow_windows_numbers() {
        assert_eq!(PointKind::from_type(Some(12)), PointKind::Settings);
        assert_eq!(PointKind::from_type(Some(7)), PointKind::Checkpoint);
        assert_eq!(PointKind::from_type(Some(18)), PointKind::Update);
        assert_eq!(PointKind::from_type(Some(99)), PointKind::Other);
        assert_eq!(PointKind::from_type(None), PointKind::Other);
    }

    fn list_with(sequences: &[u32], read_at: OffsetDateTime) -> RestorePointList {
        RestorePointList {
            drive: "C:".into(),
            protection: SystemProtection::Unknown,
            space: None,
            points: sequences
                .iter()
                .map(|&sequence| WindowsPoint {
                    sequence,
                    name: "point".into(),
                    kind: PointKind::Other,
                    created_at: None,
                    run: None,
                    by_ossi: false,
                })
                .collect(),
            read_at,
        }
    }

    struct FakePoints {
        outcome: RestoreOutcome,
        sequence: Option<i64>,
        ended: bool,
    }

    impl RestorePoints for FakePoints {
        fn begin(&mut self, _description: &str) -> RestorePoint {
            RestorePoint {
                outcome: self.outcome,
                sequence: self.sequence,
                created_at: None,
                code: None,
                duration_ms: Some(0),
            }
        }

        fn end(&mut self, _point: &RestorePoint) {
            self.ended = true;
        }
    }

    #[test]
    fn creating_settles_without_holding_the_store_lock() {
        let temp = temp_store();
        let store = &temp.store;
        let cancel = Cancel::new();
        let mut fake = FakePoints {
            outcome: RestoreOutcome::Created,
            sequence: Some(7),
            ended: false,
        };
        let mut reads = 0u32;
        let mut lock_free = Vec::new();
        let created = create_with(
            store,
            "Before drivers",
            &mut fake,
            || {
                reads += 1;
                lock_free.push(store.lock().is_ok());
                let sequences: &[u32] = if reads > 1 { &[7] } else { &[] };
                Ok(list_with(sequences, OffsetDateTime::UNIX_EPOCH))
            },
            &cancel,
            Duration::from_secs(2),
            Duration::from_millis(5),
        );
        let created = match created {
            Ok(created) => created,
            Err(error) => panic!("create failed: {error}"),
        };
        assert_eq!(created.point.sequence, Some(7));
        assert!(fake.ended);
        assert_eq!(reads, 2);
        assert_eq!(
            lock_free,
            vec![true, true],
            "the store lock must be free while Windows settles"
        );
    }

    #[test]
    fn deleting_settles_without_holding_the_store_lock() {
        let temp = temp_store();
        let store = &temp.store;
        let cancel = Cancel::new();
        let removed = std::cell::Cell::new(false);
        let mut lock_free = Vec::new();
        let after = delete_with(
            store,
            7,
            || {
                lock_free.push(store.lock().is_ok());
                let sequences: &[u32] = if removed.get() { &[] } else { &[7] };
                Ok(list_with(sequences, OffsetDateTime::UNIX_EPOCH))
            },
            |_| {
                removed.set(true);
                0
            },
            &cancel,
            Duration::from_secs(2),
            Duration::from_millis(5),
        );
        let after = match after {
            Ok(after) => after,
            Err(error) => panic!("delete failed: {error}"),
        };
        assert!(after.points.is_empty());
        assert_eq!(
            lock_free.first().copied(),
            Some(false),
            "the check and removal happen under the lock"
        );
        assert!(
            lock_free[1..].iter().all(|free| *free),
            "settle must not hold the lock: {lock_free:?}"
        );
    }

    #[test]
    fn settling_stops_when_cancelled() {
        let temp = temp_store();
        let cancel = Cancel::new();
        let mut fake = FakePoints {
            outcome: RestoreOutcome::Created,
            sequence: Some(7),
            ended: false,
        };
        let started = Instant::now();
        let result = create_with(
            &temp.store,
            "Before drivers",
            &mut fake,
            || {
                cancel.cancel();
                Ok(list_with(&[], OffsetDateTime::UNIX_EPOCH))
            },
            &cancel,
            Duration::from_secs(1),
            Duration::from_millis(5),
        );
        assert!(matches!(result, Err(RestorePointError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn creating_fails_when_the_point_never_shows_up() {
        let temp = temp_store();
        let mut fake = FakePoints {
            outcome: RestoreOutcome::Created,
            sequence: Some(7),
            ended: false,
        };
        let started = Instant::now();
        let result = create_with(
            &temp.store,
            "Before drivers",
            &mut fake,
            || Ok(list_with(&[], OffsetDateTime::UNIX_EPOCH)),
            &Cancel::new(),
            Duration::from_millis(60),
            Duration::from_millis(5),
        );
        assert!(matches!(
            result,
            Err(RestorePointError::NotVerified { sequence: 7 })
        ));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
