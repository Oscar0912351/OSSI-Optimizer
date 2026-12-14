//! The service control manager: what runs, and a service's start type
//! (the `service` operation, 03 §8).

use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, ERROR_SERVICE_ALREADY_RUNNING,
    ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE,
};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
    EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QueryServiceConfig2W, QueryServiceConfigW,
    QueryServiceStatus, StartServiceW, ENUM_SERVICE_STATUS_PROCESSW, ENUM_SERVICE_TYPE,
    QUERY_SERVICE_CONFIGW, SC_ENUM_PROCESS_INFO, SC_HANDLE, SC_MANAGER_CONNECT,
    SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_AUTO_START, SERVICE_BOOT_START,
    SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONTROL_STOP,
    SERVICE_DELAYED_AUTO_START_INFO, SERVICE_DEMAND_START, SERVICE_DISABLED, SERVICE_ERROR,
    SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED, SERVICE_SYSTEM_START,
    SERVICE_WIN32,
};

use super::wide;
use crate::profile::ProbeResult;

struct Handle(SC_HANDLE);

/// One connection to the service control manager, reused for every service
/// a scan reads. The connection holds no service state.
pub(crate) struct Manager(Handle);

impl Manager {
    pub(crate) fn open() -> ProbeResult<Manager> {
        // SAFETY: local manager; the handle is closed by `Handle`.
        Ok(Manager(Handle(unsafe {
            OpenSCManagerW(
                PCWSTR::null(),
                PCWSTR::null(),
                SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE,
            )?
        })))
    }

    /// Whether the service `name` (its short name) is running.
    pub(crate) fn is_running(&self, name: &str) -> ProbeResult<bool> {
        let name = wide(name);
        let mut status = SERVICE_STATUS::default();
        // SAFETY: the name is null-terminated; query access only; the handle
        // is closed by `Handle`.
        unsafe {
            let service = Handle(OpenServiceW(
                self.0 .0,
                PCWSTR(name.as_ptr()),
                SERVICE_QUERY_STATUS,
            )?);
            QueryServiceStatus(service.0, &mut status)?;
        }
        Ok(status.dwCurrentState == SERVICE_RUNNING)
    }
}

/// Whether the service `name` (its short name) is running.
pub(crate) fn is_running(name: &str) -> ProbeResult<bool> {
    Manager::open()?.is_running(name)
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        if let Err(error) = unsafe { CloseServiceHandle(self.0) } {
            log::warn!("services: manager handle could not be closed: {error}");
        }
    }
}

/// Win32 services that are running right now (06 §3.2).
pub(crate) fn running_count() -> ProbeResult<u32> {
    // SAFETY: local manager, enumerate access only; closed by `Handle`.
    let manager = Handle(unsafe {
        OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE)?
    });
    // ENUM_SERVICE_STATUS_PROCESSW holds pointers; keep the buffer aligned.
    let mut buffer: Vec<u64> = vec![0; 8 * 1024];
    let mut resume = 0u32;
    let mut running = 0u32;
    loop {
        let mut needed = 0u32;
        let mut returned = 0u32;
        // SAFETY: the byte view covers the whole buffer; the API fills it
        // with `returned` structures followed by their strings.
        let result = unsafe {
            let bytes =
                std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8);
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                Some(bytes),
                &mut needed,
                &mut returned,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        let more = match result {
            Ok(()) => false,
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() => true,
            Err(error) => return Err(error.into()),
        };
        // SAFETY: the API wrote `returned` structures at the start.
        let services = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                returned as usize,
            )
        };
        running += services
            .iter()
            .filter(|service| service.ServiceStatusProcess.dwCurrentState == SERVICE_RUNNING)
            .count() as u32;
        if !more {
            return Ok(running);
        }
        if returned == 0 {
            buffer.resize((needed as usize).div_ceil(8).max(buffer.len() * 2), 0);
        }
    }
}

/// How a service starts, as a snapshot keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Startup {
    Boot,
    System,
    Auto,
    /// Automatic (Delayed Start).
    AutoDelayed,
    Manual,
    Disabled,
}

impl Startup {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Startup::Boot => "boot",
            Startup::System => "system",
            Startup::Auto => "auto",
            Startup::AutoDelayed => "auto_delayed",
            Startup::Manual => "manual",
            Startup::Disabled => "disabled",
        }
    }

    pub(crate) fn parse(code: &str) -> Option<Self> {
        [
            Startup::Boot,
            Startup::System,
            Startup::Auto,
            Startup::AutoDelayed,
            Startup::Manual,
            Startup::Disabled,
        ]
        .into_iter()
        .find(|s| s.code() == code)
    }

    /// Windows starts it by itself, so a restore starts it again.
    pub(crate) fn automatic(self) -> bool {
        matches!(self, Startup::Auto | Startup::AutoDelayed)
    }

    fn start_type(self) -> SERVICE_START_TYPE {
        match self {
            Startup::Boot => SERVICE_BOOT_START,
            Startup::System => SERVICE_SYSTEM_START,
            Startup::Auto | Startup::AutoDelayed => SERVICE_AUTO_START,
            Startup::Manual => SERVICE_DEMAND_START,
            Startup::Disabled => SERVICE_DISABLED,
        }
    }
}

/// Only plain service names reach the service control manager.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

/// Opens `name` on an already open manager with `access`, or `None` when the
/// machine has no such service.
fn open_with(manager: SC_HANDLE, name: &str, access: u32) -> windows::core::Result<Option<Handle>> {
    if !valid_name(name) {
        return Err(ERROR_SERVICE_DOES_NOT_EXIST.into());
    }
    let wide_name = wide(name);
    // SAFETY: the manager is open; the name is null-terminated; the service
    // handle is closed by `Handle`.
    unsafe {
        match OpenServiceW(manager, PCWSTR(wide_name.as_ptr()), access) {
            Ok(service) => Ok(Some(Handle(service))),
            Err(error) if error.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// Opens `name` with `access`, or `None` when the machine has no such
/// service. Opens its own manager, for a single write.
fn open(name: &str, access: u32) -> windows::core::Result<Option<Handle>> {
    // SAFETY: local manager with connect access only; closed by `Handle`.
    let manager =
        Handle(unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)? });
    open_with(manager.0, name, access)
}

fn delayed(service: &Handle) -> bool {
    let mut info = SERVICE_DELAYED_AUTO_START_INFO::default();
    let mut needed = 0u32;
    // SAFETY: the byte view covers exactly the structure the level fills.
    let read = unsafe {
        let bytes = std::slice::from_raw_parts_mut(
            (&raw mut info).cast::<u8>(),
            size_of::<SERVICE_DELAYED_AUTO_START_INFO>(),
        );
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            Some(bytes),
            &mut needed,
        )
    };
    read.is_ok() && info.fDelayedAutostart.as_bool()
}

impl Manager {
    /// The start type of `name`, or `None` when the machine has no such
    /// service. Reading needs no elevation.
    pub(crate) fn startup(&self, name: &str) -> ProbeResult<Option<Startup>> {
        let Some(service) = open_with(self.0 .0, name, SERVICE_QUERY_CONFIG)? else {
            return Ok(None);
        };
        startup_of(&service)
    }
}

fn startup_of(service: &Handle) -> ProbeResult<Option<Startup>> {
    // QUERY_SERVICE_CONFIGW holds pointers; keep the buffer aligned. 8 KB is
    // the documented maximum.
    let mut buffer: Vec<u64> = vec![0; 1024];
    let mut needed = 0u32;
    // SAFETY: the buffer is aligned for the structure and its size is given
    // in bytes; the structure is only read after the call succeeded.
    let start = unsafe {
        let result = QueryServiceConfigW(
            service.0,
            Some(buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>()),
            (buffer.len() * 8) as u32,
            &mut needed,
        );
        match result {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {
                return Err(crate::profile::failed(
                    "the service configuration is too large",
                ))
            }
            Err(error) => return Err(error.into()),
        }
        (*buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>()).dwStartType
    };
    Ok(Some(match start {
        SERVICE_BOOT_START => Startup::Boot,
        SERVICE_SYSTEM_START => Startup::System,
        SERVICE_AUTO_START if delayed(service) => Startup::AutoDelayed,
        SERVICE_AUTO_START => Startup::Auto,
        SERVICE_DEMAND_START => Startup::Manual,
        SERVICE_DISABLED => Startup::Disabled,
        other => {
            return Err(crate::profile::failed(&format!(
                "unknown service start type {}",
                other.0
            )))
        }
    }))
}

/// The start type of `name`, or `None` when the machine has no such service.
pub(crate) fn startup(name: &str) -> ProbeResult<Option<Startup>> {
    Manager::open()?.startup(name)
}

/// Sets how `name` starts. Nothing else in its configuration is touched.
pub(crate) fn set_startup(name: &str, startup: Startup) -> windows::core::Result<()> {
    let service = open(name, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_CONFIG)?
        .ok_or_else(|| windows::core::Error::from(ERROR_SERVICE_DOES_NOT_EXIST))?;
    // SAFETY: every other member is "no change" or null, which the API
    // documents as leaving it alone.
    unsafe {
        ChangeServiceConfigW(
            service.0,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            startup.start_type(),
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )?;
    }
    if startup.automatic() {
        let info = SERVICE_DELAYED_AUTO_START_INFO {
            fDelayedAutostart: (startup == Startup::AutoDelayed).into(),
        };
        // SAFETY: the pointer is to the structure the level names and lives
        // through the call.
        unsafe {
            ChangeServiceConfig2W(
                service.0,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some((&raw const info).cast()),
            )?;
        }
    }
    Ok(())
}

fn state(service: &Handle) -> windows::core::Result<SERVICE_STATUS> {
    let mut status = SERVICE_STATUS::default();
    // SAFETY: plain output structure.
    unsafe { QueryServiceStatus(service.0, &mut status)? };
    Ok(status)
}

/// Stops `name` and waits until it has stopped. `Ok(false)` when it was
/// still running at `limit`.
pub(crate) fn stop(name: &str, limit: Duration) -> windows::core::Result<bool> {
    let Some(service) = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS)? else {
        return Ok(true);
    };
    if state(&service)?.dwCurrentState == SERVICE_STOPPED {
        return Ok(true);
    }
    let mut status = SERVICE_STATUS::default();
    // SAFETY: plain output structure; the handle has stop access.
    match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
        Ok(()) => {}
        Err(error) if error.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => return Ok(true),
        Err(error) => return Err(error),
    }
    let started = Instant::now();
    loop {
        if state(&service)?.dwCurrentState == SERVICE_STOPPED {
            return Ok(true);
        }
        if started.elapsed() >= limit {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Asks `name` to start; a service that already runs is fine.
pub(crate) fn start(name: &str) -> windows::core::Result<()> {
    let service = open(name, SERVICE_START)?
        .ok_or_else(|| windows::core::Error::from(ERROR_SERVICE_DOES_NOT_EXIST))?;
    // SAFETY: no arguments are passed to the service.
    match unsafe { StartServiceW(service.0, None) } {
        Ok(()) => Ok(()),
        Err(error) if error.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_types_round_trip_through_their_codes() {
        for startup in [
            Startup::Boot,
            Startup::System,
            Startup::Auto,
            Startup::AutoDelayed,
            Startup::Manual,
            Startup::Disabled,
        ] {
            assert_eq!(Startup::parse(startup.code()), Some(startup));
        }
        assert_eq!(Startup::parse("on"), None);
    }

    #[test]
    fn only_plain_service_names_are_looked_up() {
        assert!(valid_name("WSearch"));
        assert!(!valid_name(""));
        assert!(!valid_name(r"..\WSearch"));
        assert!(!valid_name("W Search"));
    }

    /// Read only, on this machine: every Windows has the Event Log service
    /// and none has this made-up one.
    #[test]
    fn a_real_service_has_a_start_type_and_a_missing_one_has_none() {
        assert_eq!(startup("EventLog").unwrap(), Some(Startup::Auto));
        assert_eq!(startup("OssiNoSuchService").unwrap(), None);
    }
}
