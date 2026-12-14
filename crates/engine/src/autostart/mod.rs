//! The Startup tab (15): every app that starts when the user signs in, what
//! Windows recorded it cost at sign-in, what it uses now, and a switch that
//! works the way Settings > Apps > Startup does.
//!
//! A switch is the user's own choice, like in Task Manager: it is no run in
//! History and is undone with the same switch (15 §6). It is read back and
//! holds the data folder's lock, so it never runs during an apply or undo.

mod packaged;
pub(crate) mod record;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::catalog::ops::StartupLocation;
use crate::ops::startup::{self, approved, approved_key, Listed};
use crate::ops::write::disabled_now;
use crate::profile::user::{interactive_user, InteractiveUser};
use crate::profile::UnknownReason;
use crate::store::{Store, StoreError};
use crate::sys::registry::{self, RegValue};
use crate::sys::services::{self, Startup as ServiceStart};
use crate::sys::wmi::Wmi;
use crate::sys::{icon, running, shell, token, version};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

use record::{normal, Matcher, Node};
pub use record::{Impact, SignInImpact};

/// The Diagnostic Policy Service writes the sign-in record (and boot event
/// 100, 06 §7).
const RECORDER: &str = "DPS";
/// The trace session the recorder reads. With its autologger off, the
/// service stops by itself right after it starts.
const RECORDER_TRACE: &str = r"SYSTEM\CurrentControlSet\Control\WMI\Autologger\DiagLog";
const PACKAGED: &str = "package";
/// A record of this sign-in is only expected once it has had time to be
/// written (90 s after sign-in) and the user has been signed in a while.
const SETTLED_S: u64 = 300;

/// Where an app is started from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum AutostartSource {
    RunUser,
    RunMachine,
    RunMachine32,
    FolderUser,
    FolderCommon,
    Packaged,
}

impl From<StartupLocation> for AutostartSource {
    fn from(location: StartupLocation) -> Self {
        match location {
            StartupLocation::RunUser => Self::RunUser,
            StartupLocation::RunMachine => Self::RunMachine,
            StartupLocation::RunMachine32 => Self::RunMachine32,
            StartupLocation::FolderUser => Self::FolderUser,
            StartupLocation::FolderCommon => Self::FolderCommon,
        }
    }
}

/// Why All in never turns an app off (04 §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum KeptReason {
    /// No valid signature, so it cannot be recognised.
    Unsigned,
    /// Signed by Windows or in the Windows folder.
    Windows,
    /// A registered security product.
    Security,
    /// From the publisher of a sound, display or input driver.
    Driver,
    /// Belongs to a service or kernel driver: anti-cheat, VPN, device software.
    Service,
}

impl KeptReason {
    /// For logs.
    pub fn text(self) -> &'static str {
        match self {
            Self::Unsigned => "no valid signature",
            Self::Windows => "part of Windows",
            Self::Security => "a security product",
            Self::Driver => "from the publisher of a sound, display or input driver",
            Self::Service => "belongs to a service or driver",
        }
    }
}

/// What All in does with the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AllIn {
    TurnsOff,
    Keeps {
        reason: KeptReason,
    },
    /// Packaged apps' startup tasks are not in the catalogue.
    Untouched,
}

/// The app's processes running now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RunningNow {
    pub processes: u32,
    /// Private working set, as Task Manager's Memory column.
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AutostartEntry {
    /// `<location>:<name>` as in the catalogue, or `package:<family>:<task>`.
    pub id: String,
    pub name: String,
    /// The verified signer, or the package's publisher.
    pub publisher: Option<String>,
    pub source: AutostartSource,
    /// The program it starts, when it could be resolved.
    pub program: Option<String>,
    /// The app's icon as a `data:image/png` URL; `None` when it has none
    /// or it could not be read.
    pub icon: Option<String>,
    pub enabled: bool,
    /// Set by policy; the switch cannot change it.
    pub by_policy: bool,
    pub all_in: AllIn,
    /// `None`: Windows has no record of it at sign-in ("Not measured").
    pub at_sign_in: Option<SignInImpact>,
    /// `None`: not running now (or the processes could not be read, see
    /// `AutostartList::live`).
    pub now: Option<RunningNow>,
}

/// The state of the service that records sign-ins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum RecorderState {
    Running,
    /// Stopped, but may be started (automatic or manual start).
    Stopped,
    Disabled,
    /// Its trace session (the DiagLog autologger) is turned off, so it
    /// stops right after it starts.
    TraceOff,
    /// The trace was turned on after Windows started; it records from the
    /// next restart.
    RestartPending,
    Missing,
    Unknown,
}

/// Windows' own record of the sign-ins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct StartupRecord {
    pub sign_ins: u32,
    #[serde(with = "time::serde::rfc3339::option")]
    #[cfg_attr(feature = "specta", specta(type = Option<String>))]
    pub newest: Option<OffsetDateTime>,
    /// The newest record is older than this start of Windows.
    pub stale: bool,
    pub recorder: RecorderState,
    /// Why the record could not be read at all.
    pub unavailable: Option<UnknownReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct AutostartList {
    pub entries: Vec<AutostartEntry>,
    pub record: StartupRecord,
    /// Whether the running processes could be read.
    pub live: bool,
    /// Why packaged apps could not be read, when they could not.
    pub packaged_unavailable: Option<UnknownReason>,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "specta", specta(type = String))]
    pub read_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum AutostartError {
    #[error("the startup apps could not be read: {reason}")]
    Unreadable { reason: UnknownReason },
    #[error("the app runs as another user than the one signed in")]
    OtherUser,
    #[error("{id} is no longer a startup app")]
    NotFound { id: String },
    #[error("{id} is set by policy")]
    ByPolicy { id: String },
    #[error("{id} could not be changed: {message}")]
    Write { id: String, message: String },
    #[error("{id} did not change when read back")]
    NotVerified { id: String },
    #[error("{store}")]
    Store { store: StoreError },
    #[error("the Diagnostic Policy Service is disabled")]
    RecorderDisabled,
    #[error("the Diagnostic Policy Service could not be started: {message}")]
    Recorder { message: String },
}

impl From<UnknownReason> for AutostartError {
    fn from(reason: UnknownReason) -> Self {
        match reason {
            UnknownReason::OtherUser => Self::OtherUser,
            reason => Self::Unreadable { reason },
        }
    }
}

impl From<StoreError> for AutostartError {
    fn from(store: StoreError) -> Self {
        Self::Store { store }
    }
}

/// The signed-in user, who must be the user the process runs as: the
/// Startup folder and packages are the process user's (01 §5).
fn user() -> Result<InteractiveUser, AutostartError> {
    let user = interactive_user()?;
    let process = token::process_user_sid()?;
    if !process.eq_ignore_ascii_case(&user.sid) {
        return Err(AutostartError::OtherUser);
    }
    Ok(user)
}

fn windows_dir() -> String {
    format!(
        "{}\\",
        normal(&shell::expand("%SystemRoot%")).trim_end_matches('\\')
    )
}

fn recorder() -> RecorderState {
    let state = service_state();
    if !matches!(state, RecorderState::Stopped | RecorderState::Unknown) {
        return state;
    }
    match registry::read_dword(HKEY_LOCAL_MACHINE, RECORDER_TRACE, "Start") {
        Ok(Some(0)) => RecorderState::TraceOff,
        Ok(Some(_)) if trace_turned_on_since_start() => RecorderState::RestartPending,
        Ok(_) => state,
        Err(reason) => {
            log::warn!("autostart: the recorder's trace could not be read: {reason}");
            state
        }
    }
}

/// An autologger only starts with the kernel, so a trace key written after
/// the kernel started (Fast Startup keeps it running) waits for a restart.
fn trace_turned_on_since_start() -> bool {
    let written = match registry::last_written(HKEY_LOCAL_MACHINE, RECORDER_TRACE) {
        Ok(Some(written)) => written,
        Ok(None) => return false,
        Err(reason) => {
            log::warn!("autostart: when the recorder's trace changed could not be read: {reason}");
            return false;
        }
    };
    // SAFETY: no arguments.
    let ticks = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    written_after_start(written, now_filetime(), ticks)
}

fn now_filetime() -> u64 {
    // SAFETY: no arguments.
    let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime)
}

/// FILETIMEs count 100 ns; the tick count is milliseconds since the kernel
/// started.
fn written_after_start(written: u64, now: u64, ticks_ms: u64) -> bool {
    written > now.saturating_sub(ticks_ms.saturating_mul(10_000))
}

fn service_state() -> RecorderState {
    match services::startup(RECORDER) {
        Ok(None) => RecorderState::Missing,
        Ok(Some(ServiceStart::Disabled)) => RecorderState::Disabled,
        Ok(Some(_)) => match services::is_running(RECORDER) {
            Ok(true) => RecorderState::Running,
            Ok(false) => RecorderState::Stopped,
            Err(reason) => {
                log::warn!("autostart: the recorder's state could not be read: {reason}");
                RecorderState::Unknown
            }
        },
        Err(reason) => {
            log::warn!("autostart: the recorder's start type could not be read: {reason}");
            RecorderState::Unknown
        }
    }
}

/// Seconds since Windows started; the tick count when the event log does
/// not say.
fn since_start() -> u64 {
    crate::measure::boot::since_start().unwrap_or_else(|_| {
        // SAFETY: no arguments.
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() / 1000 }
    })
}

fn is_stale(newest: Option<OffsetDateTime>, now: OffsetDateTime, since_start: u64) -> bool {
    let Some(newest) = newest else {
        return false;
    };
    let started = now - time::Duration::seconds(i64::try_from(since_start).unwrap_or(i64::MAX));
    since_start >= SETTLED_S && newest < started
}

fn kept(reason: Option<startup::Kept>) -> AllIn {
    match reason {
        None => AllIn::TurnsOff,
        Some(kept) => AllIn::Keeps {
            reason: match kept {
                startup::Kept::Unsigned => KeptReason::Unsigned,
                startup::Kept::Windows => KeptReason::Windows,
                startup::Kept::Security => KeptReason::Security,
                startup::Kept::Driver => KeptReason::Driver,
                startup::Kept::Service => KeptReason::Service,
            },
        },
    }
}

/// What each app uses now: its processes and their children.
fn now(matchers: &[Matcher]) -> Option<Vec<Option<RunningNow>>> {
    let processes = running::processes()
        .inspect_err(|reason| {
            log::warn!("autostart: running processes could not be read: {reason}")
        })
        .ok()?;
    let images: Vec<String> = processes
        .iter()
        .map(|p| p.image.as_deref().map(normal).unwrap_or_default())
        .collect();
    let by_pid: HashMap<u32, usize> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i))
        .collect();
    let nodes: Vec<Node> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| Node {
            image: &images[i],
            // Toolhelp keeps the parent's PID after it exits, so a newer
            // process with that PID is not the parent.
            parent: by_pid.get(&p.parent).copied().filter(|&parent| {
                matches!(
                    (processes[parent].created, p.created),
                    (Some(parent), Some(child)) if parent <= child
                )
            }),
        })
        .collect();
    Some(
        record::attribute(&nodes, matchers)
            .into_iter()
            .map(|owned| {
                (!owned.is_empty()).then(|| RunningNow {
                    processes: owned.len() as u32,
                    memory_bytes: owned
                        .iter()
                        .filter_map(|&i| processes[i].private_bytes)
                        .sum(),
                })
            })
            .collect(),
    )
}

/// A description without the web address some programs add, such as
/// `Discord - https://discord.com/`.
fn short_name(description: &str) -> String {
    description
        .split_once(" - http")
        .map_or(description, |(name, _)| name)
        .trim()
        .to_owned()
}

struct Draft {
    entry: AutostartEntry,
    matcher: Matcher,
}

fn from_listed(listed: Listed, windows_dir: &str) -> Draft {
    let matcher = Matcher {
        program: listed.program.as_deref().map(normal),
        folder: listed
            .program
            .as_deref()
            .and_then(|p| record::own_folder(p, windows_dir)),
    };
    let file = listed
        .program
        .as_deref()
        .filter(|p| std::path::Path::new(p).is_file());
    Draft {
        entry: AutostartEntry {
            id: listed.entry.id,
            // Task Manager names an app by its description, not by the
            // value or file name.
            name: file
                .and_then(version::description)
                .map(|text| short_name(&text))
                .unwrap_or(listed.entry.name),
            icon: file.and_then(icon::of_program),
            publisher: listed.entry.publisher,
            source: listed.entry.location.into(),
            program: listed.program,
            enabled: listed.enabled,
            by_policy: false,
            all_in: kept(listed.kept),
            at_sign_in: None,
            now: None,
        },
        matcher,
    }
}

fn from_task(task: packaged::Task) -> Draft {
    Draft {
        matcher: Matcher {
            program: None,
            folder: task
                .folder
                .as_deref()
                .map(|f| format!("{}\\", normal(f).trim_end_matches('\\'))),
        },
        entry: AutostartEntry {
            id: format!("{PACKAGED}:{}:{}", task.family, task.task),
            name: task.name,
            publisher: task.publisher,
            source: AutostartSource::Packaged,
            program: task.folder,
            icon: task.logo.as_deref().and_then(icon::of_png_file),
            enabled: packaged::runs(task.state),
            by_policy: packaged::by_policy(task.state),
            all_in: AllIn::Untouched,
            at_sign_in: None,
            now: None,
        },
    }
}

/// Every app that starts at sign-in, with what it costs. Reads only. Needs
/// COM on the calling thread (`ComScope`) and elevation for the record.
pub fn list() -> Result<AutostartList, AutostartError> {
    let user = user()?;
    let windows_dir = windows_dir();
    let wmi = Wmi::new()
        .inspect_err(|reason| log::warn!("autostart: WMI is not available: {reason}"))
        .ok();
    let mut drafts: Vec<Draft> = startup::list(&user, wmi.as_ref())?
        .into_iter()
        .map(|listed| from_listed(listed, &windows_dir))
        .collect();
    let packaged_unavailable = match packaged::list(&user.sid) {
        Ok(tasks) => {
            drafts.extend(tasks.into_iter().map(from_task));
            None
        }
        Err(reason) => {
            log::warn!("autostart: packaged apps could not be read: {reason}");
            Some(reason)
        }
    };
    let matchers: Vec<Matcher> = drafts.iter().map(|d| d.matcher.clone()).collect();

    let (sign_ins, unavailable) = match record::read(&user.sid) {
        Ok(sign_ins) => (sign_ins, None),
        Err(reason) => {
            log::warn!("autostart: the sign-in record could not be read: {reason}");
            (Vec::new(), Some(reason))
        }
    };
    let impacts = record::impacts(&sign_ins, &matchers);
    let live = now(&matchers);
    let read_at = OffsetDateTime::now_utc();
    let newest = sign_ins.first().map(|s| s.at);
    let record = StartupRecord {
        sign_ins: sign_ins.len() as u32,
        newest,
        stale: is_stale(newest, read_at, since_start()),
        recorder: recorder(),
        unavailable,
    };
    let entries = drafts
        .into_iter()
        .enumerate()
        .map(|(i, draft)| AutostartEntry {
            at_sign_in: impacts[i].clone(),
            now: live.as_ref().and_then(|l| l[i]),
            ..draft.entry
        })
        .collect();
    Ok(AutostartList {
        entries,
        record,
        live: live.is_some(),
        packaged_unavailable,
        read_at,
    })
}

fn location(code: &str) -> Option<StartupLocation> {
    [
        StartupLocation::RunUser,
        StartupLocation::RunMachine,
        StartupLocation::RunMachine32,
        StartupLocation::FolderUser,
        StartupLocation::FolderCommon,
    ]
    .into_iter()
    .find(|l| l.code() == code)
}

/// What Windows writes when an app is turned on again in Settings.
fn enabled_bytes() -> Vec<u8> {
    let mut bytes = vec![0; 12];
    bytes[0] = 2;
    bytes
}

/// A name that stays inside its key or folder.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.contains(['\\', '/']) && name != "." && name != ".."
}

/// What the id names: a Run or folder entry, or a packaged task.
#[derive(Debug, PartialEq, Eq)]
enum Parsed<'a> {
    Entry(StartupLocation, &'a str),
    Task(&'a str, &'a str),
}

fn parse_id(id: &str) -> Option<Parsed<'_>> {
    let (kind, rest) = id.split_once(':')?;
    if kind == PACKAGED {
        let (family, task) = rest.split_once(':')?;
        return (plain(family) && plain(task) && !task.contains(':'))
            .then_some(Parsed::Task(family, task));
    }
    let location = location(kind)?;
    plain(rest).then_some(Parsed::Entry(location, rest))
}

/// Turns one app on or off for the next sign-in, the way Settings does,
/// and returns the state read back. Only ids of apps that still start are
/// accepted. Holds the data folder's lock (05 §3).
pub fn set_enabled(store: &Store, id: &str, enabled: bool) -> Result<bool, AutostartError> {
    let user = user()?;
    let not_found = || AutostartError::NotFound { id: id.to_owned() };
    let parsed = parse_id(id).ok_or_else(not_found)?;
    let _lock = store.lock()?;
    let write = |error: windows::core::Error| AutostartError::Write {
        id: id.to_owned(),
        message: error.message(),
    };
    let now = match parsed {
        Parsed::Task(family, task) => {
            let state = packaged::state(&user.sid, family, task)?.ok_or_else(not_found)?;
            if packaged::by_policy(state) {
                return Err(AutostartError::ByPolicy { id: id.to_owned() });
            }
            if packaged::runs(state) != enabled {
                let new = if enabled {
                    packaged::ENABLED
                } else {
                    packaged::DISABLED_BY_USER
                };
                packaged::set_state(&user.sid, family, task, new).map_err(write)?;
            }
            packaged::state(&user.sid, family, task)?.is_some_and(packaged::runs)
        }
        Parsed::Entry(location, name) => {
            if !startup::exists(location, name, &user.sid)? {
                return Err(not_found());
            }
            let (root, key) = approved_key(location, &user.sid);
            let current = registry::read_value(root, &key, name)?;
            if approved(current.as_ref()) != enabled {
                let bytes = if enabled {
                    enabled_bytes()
                } else {
                    disabled_now()
                };
                registry::set_value(root, &key, name, &RegValue::Binary(bytes)).map_err(write)?;
            }
            approved(registry::read_value(root, &key, name)?.as_ref())
        }
    };
    if now != enabled {
        log::warn!("autostart: {id} did not change to {enabled} when read back");
        return Err(AutostartError::NotVerified { id: id.to_owned() });
    }
    log::info!(
        "autostart: {id} turned {}",
        if enabled { "on" } else { "off" }
    );
    Ok(now)
}

/// Turns the DiagLog autologger back on (Windows' default), which the
/// service needs; it records from the next restart.
fn turn_on_trace() -> Result<RecorderState, AutostartError> {
    registry::set_value(
        HKEY_LOCAL_MACHINE,
        RECORDER_TRACE,
        "Start",
        &RegValue::Dword(1),
    )
    .map_err(|error| AutostartError::Recorder {
        message: format!(
            "the DiagLog trace could not be turned on: {}",
            error.message()
        ),
    })?;
    if registry::read_dword(HKEY_LOCAL_MACHINE, RECORDER_TRACE, "Start")? != Some(1) {
        return Err(AutostartError::Recorder {
            message: "the DiagLog trace did not turn on when read back".into(),
        });
    }
    log::info!("autostart: the DiagLog trace is on; it records from the next restart");
    Ok(RecorderState::RestartPending)
}

/// Starts the Diagnostic Policy Service, which records the next sign-in
/// (15 §10 F2). Its start type is never changed: a disabled service stays
/// disabled. When its trace is off, the trace is turned on instead.
pub fn start_recording() -> Result<RecorderState, AutostartError> {
    match recorder() {
        RecorderState::Running => return Ok(RecorderState::Running),
        RecorderState::Disabled => return Err(AutostartError::RecorderDisabled),
        RecorderState::RestartPending => return Ok(RecorderState::RestartPending),
        RecorderState::TraceOff => return turn_on_trace(),
        RecorderState::Missing => {
            return Err(AutostartError::Recorder {
                message: "the service is not installed".into(),
            })
        }
        RecorderState::Stopped | RecorderState::Unknown => {}
    }
    services::start(RECORDER).map_err(|error| AutostartError::Recorder {
        message: error.message(),
    })?;
    let started = Instant::now();
    loop {
        let state = recorder();
        if state == RecorderState::Running || started.elapsed() >= Duration::from_secs(10) {
            log::info!("autostart: the Diagnostic Policy Service is {state:?}");
            return Ok(state);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_name_only_what_they_may() {
        assert_eq!(
            parse_id("run-user:Spotify"),
            Some(Parsed::Entry(StartupLocation::RunUser, "Spotify"))
        );
        assert_eq!(
            parse_id("folder-common:Tool.lnk"),
            Some(Parsed::Entry(StartupLocation::FolderCommon, "Tool.lnk"))
        );
        assert_eq!(
            parse_id("package:Agilebits.1Password_amwd9z03whsfe:1PasswordStartup"),
            Some(Parsed::Task(
                "Agilebits.1Password_amwd9z03whsfe",
                "1PasswordStartup"
            ))
        );
        assert_eq!(parse_id("run-user:..\\x"), None);
        assert_eq!(parse_id("folder-user:..\\..\\evil.lnk"), None);
        assert_eq!(parse_id("folder-user:.."), None);
        assert_eq!(parse_id("run-other:x"), None);
        assert_eq!(parse_id("package:a\\b:c"), None);
        assert_eq!(parse_id("package:a:b:c"), None);
        assert_eq!(parse_id("Spotify"), None);
        assert_eq!(parse_id("run-user:"), None);
    }

    #[test]
    fn the_trace_waits_for_a_restart_only_when_written_since_start() {
        let now = 134_000_000_000_000_000;
        let hour_ms = 3_600_000;
        assert!(written_after_start(now - 10_000_000, now, hour_ms));
        assert!(!written_after_start(
            now - 2 * hour_ms * 10_000,
            now,
            hour_ms
        ));
    }

    #[test]
    fn a_web_address_is_cut_from_the_name() {
        assert_eq!(short_name("Discord - https://discord.com/"), "Discord");
        assert_eq!(short_name("SteelSeries GG"), "SteelSeries GG");
        assert_eq!(short_name("Win - Tools"), "Win - Tools");
    }

    #[test]
    fn turning_on_writes_what_windows_writes() {
        let on = enabled_bytes();
        assert_eq!(on.len(), 12);
        assert!(approved(Some(&RegValue::Binary(on))));
        let off = disabled_now();
        assert_eq!(off.len(), 12);
        assert!(!approved(Some(&RegValue::Binary(off))));
    }

    #[test]
    fn a_record_older_than_this_start_is_stale() {
        let now = OffsetDateTime::UNIX_EPOCH + time::Duration::days(10);
        let hour = 3600;
        let before = now - time::Duration::hours(2);
        assert!(is_stale(Some(before), now, hour));
        assert!(!is_stale(
            Some(now - time::Duration::minutes(30)),
            now,
            hour
        ));
        // Just signed in: the record may not be written yet.
        assert!(!is_stale(Some(before), now, 60));
        assert!(!is_stale(None, now, hour));
    }
}
