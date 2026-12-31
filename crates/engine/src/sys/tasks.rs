//! Scheduled tasks through the Task Scheduler COM API. The caller holds a
//! COM scope.

use windows::core::{Error, BSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, VARIANT_BOOL};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE,
    TASK_LOGON_INTERACTIVE_TOKEN,
};
use windows::Win32::System::Variant::VARIANT;

use crate::profile::{failed, ProbeResult};

fn not_found(error: &Error) -> bool {
    error.code() == ERROR_FILE_NOT_FOUND.to_hresult()
        || error.code() == ERROR_PATH_NOT_FOUND.to_hresult()
}

/// One connection to the Task Scheduler, reused for every task in a scan.
/// Connecting is the expensive part; the connection holds no state.
pub(crate) struct Scheduler {
    service: ITaskService,
}

impl Scheduler {
    /// The connection, with Windows' own error, so a write reports its code.
    fn open() -> Result<Scheduler, Error> {
        // SAFETY: COM calls on the service created here; the caller holds COM.
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let local = VARIANT::default();
            service.Connect(&local, &local, &local, &local)?;
            Ok(Scheduler { service })
        }
    }

    /// The connection, for a read that profiles the reason it failed.
    pub(crate) fn connect() -> ProbeResult<Scheduler> {
        Self::open().map_err(|error| failed(&error.message()))
    }

    /// The folder of a full task path and the task's name in it, or `None`
    /// when the folder does not exist.
    fn folder<'a>(&self, path: &'a str) -> Result<Option<(ITaskFolder, &'a str)>, Error> {
        let (folder, name) = path.rsplit_once('\\').ok_or_else(|| {
            Error::new(ERROR_PATH_NOT_FOUND.to_hresult(), "task path has no folder")
        })?;
        let folder = if folder.is_empty() { "\\" } else { folder };
        // SAFETY: a COM call on the connected service.
        match unsafe { self.service.GetFolder(&BSTR::from(folder)) } {
            Ok(folder) => Ok(Some((folder, name))),
            Err(error) if not_found(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The task at a full path, or `None` when it does not exist.
    fn task(&self, path: &str) -> Result<Option<IRegisteredTask>, Error> {
        let Some((folder, name)) = self.folder(path)? else {
            return Ok(None);
        };
        // SAFETY: a COM call on a live folder.
        match unsafe { folder.GetTask(&BSTR::from(name)) } {
            Ok(task) => Ok(Some(task)),
            Err(error) if not_found(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Whether the task is enabled, or `None` when it does not exist.
    pub(crate) fn enabled(&self, path: &str) -> ProbeResult<Option<bool>> {
        if !path.contains('\\') {
            return Err(failed("task path has no folder"));
        }
        match self.task(path)? {
            // SAFETY: a COM call on a live task.
            Some(task) => Ok(Some(unsafe { task.Enabled()? }.as_bool())),
            None => Ok(None),
        }
    }

    /// Turns the task on or off.
    pub(crate) fn set_enabled(&self, path: &str, enabled: bool) -> Result<(), Error> {
        let task = self
            .task(path)?
            .ok_or_else(|| Error::from(ERROR_FILE_NOT_FOUND.to_hresult()))?;
        // SAFETY: a COM call on a live task.
        unsafe { task.SetEnabled(VARIANT_BOOL::from(enabled)) }
    }

    /// Creates or replaces a task in an existing folder from its XML.
    pub(crate) fn register(&self, path: &str, xml: &str) -> Result<(), Error> {
        let (folder, name) = self
            .folder(path)?
            .ok_or_else(|| Error::from(ERROR_PATH_NOT_FOUND.to_hresult()))?;
        let none = VARIANT::default();
        // SAFETY: a COM call on a live folder; the strings live for the call.
        unsafe {
            folder.RegisterTask(
                &BSTR::from(name),
                &BSTR::from(xml),
                TASK_CREATE_OR_UPDATE.0,
                &none,
                &none,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &none,
            )?;
        }
        Ok(())
    }

    /// Deletes a task. `false` when it did not exist.
    pub(crate) fn delete(&self, path: &str) -> Result<bool, Error> {
        let Some((folder, name)) = self.folder(path)? else {
            return Ok(false);
        };
        // SAFETY: a COM call on a live folder.
        match unsafe { folder.DeleteTask(&BSTR::from(name), 0) } {
            Ok(()) => Ok(true),
            Err(error) if not_found(&error) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Whether the task is enabled, or `None` when it does not exist. Opens its
/// own connection, for a single read outside a scan.
pub(crate) fn enabled(path: &str) -> ProbeResult<Option<bool>> {
    Scheduler::connect()?.enabled(path)
}

/// Turns the task on or off.
pub(crate) fn set_enabled(path: &str, enabled: bool) -> Result<(), Error> {
    Scheduler::open()?.set_enabled(path, enabled)
}

/// Creates or replaces a task in an existing folder from its XML. The
/// principal in the XML decides who it runs as. It runs with that user's
/// interactive token, so no password is stored.
pub(crate) fn register(path: &str, xml: &str) -> Result<(), Error> {
    Scheduler::open()?.register(path, xml)
}

/// Has Windows check a task's XML without creating it.
#[cfg(test)]
pub(crate) fn validate(xml: &str) -> Result<(), Error> {
    use windows::Win32::System::TaskScheduler::TASK_VALIDATE_ONLY;
    let scheduler = Scheduler::open()?;
    let (folder, name) = scheduler
        .folder(r"\OSSI Optimizer - check")?
        .ok_or_else(|| Error::from(ERROR_PATH_NOT_FOUND.to_hresult()))?;
    let none = VARIANT::default();
    // SAFETY: as `register`, but only checked.
    let checked = unsafe {
        folder.RegisterTask(
            &BSTR::from(name),
            &BSTR::from(xml),
            TASK_VALIDATE_ONLY.0,
            &none,
            &none,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &none,
        )
    };
    match checked {
        // Valid gives success and no task, which the bindings call an error.
        Err(error) if error.code().is_err() => Err(error),
        _ => Ok(()),
    }
}

/// Deletes a task. `false` when it did not exist.
pub(crate) fn delete(path: &str) -> Result<bool, Error> {
    Scheduler::open()?.delete(path)
}
