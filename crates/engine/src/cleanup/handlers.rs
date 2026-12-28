//! Windows' Disk Cleanup handlers (16 §4), called the way `cleanmgr.exe`
//! calls them: `InitializeEx`, `GetSpaceUsed`, then `Purge` and
//! `Deactivate`. The interfaces are in `emptyvc.h`, which the `windows` crate
//! does not have, so they are declared here.

use std::sync::mpsc;
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_ABORT, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CLSIDFromString, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE};

use crate::measure::Cancel;
use crate::sys::{registry, wide};

pub(crate) const ROOT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches";

/// Windows' cleanup modules all read the drive. Running them all at once
/// keeps the disk busy end to end and makes the scan slower, not faster, so
/// a few run at a time and the rest wait.
const PARALLEL: usize = 3;

fn gate() -> &'static (Mutex<usize>, Condvar) {
    static GATE: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    GATE.get_or_init(|| (Mutex::new(PARALLEL), Condvar::new()))
}

/// Held while a source is measured; gives the slot back when dropped.
pub(crate) struct Permit;

impl Drop for Permit {
    fn drop(&mut self) {
        let (free, wake) = gate();
        let mut free = free.lock().unwrap_or_else(PoisonError::into_inner);
        *free += 1;
        wake.notify_one();
    }
}

/// Waits for a free slot until `deadline`, so at most `PARALLEL` sources read
/// the drive. `None` when cancelled or the wait timed out; a source then
/// leaves without taking a slot.
pub(crate) fn permit(cancel: &Cancel, deadline: Instant) -> Option<Permit> {
    let (free, wake) = gate();
    let mut free = free.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if *free > 0 {
            *free -= 1;
            return Some(Permit);
        }
        if cancel.is_cancelled() || Instant::now() >= deadline {
            return None;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        let step = left.min(Duration::from_millis(100));
        let (guard, _) = wake
            .wait_timeout(free, step)
            .unwrap_or_else(PoisonError::into_inner);
        free = guard;
    }
}

#[allow(
    non_snake_case,
    non_camel_case_types,
    clippy::upper_case_acronyms,
    clippy::too_many_arguments
)]
mod com {
    use windows::core::{HRESULT, PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Registry::HKEY;
    use windows_core::{interface, IUnknown, IUnknown_Vtbl};

    #[interface("6E793361-73C6-11D0-8469-00AA00442901")]
    pub unsafe trait IEmptyVolumeCacheCallBack: IUnknown {
        pub fn ScanProgress(&self, space_used: u64, flags: u32, status: PCWSTR) -> HRESULT;
        pub fn PurgeProgress(
            &self,
            freed: u64,
            to_free: u64,
            flags: u32,
            status: PCWSTR,
        ) -> HRESULT;
    }

    #[interface("8FCE5227-04DA-11d1-A004-00805F8ABE06")]
    pub unsafe trait IEmptyVolumeCache: IUnknown {
        pub fn Initialize(
            &self,
            key: HKEY,
            volume: PCWSTR,
            display: *mut PWSTR,
            description: *mut PWSTR,
            flags: *mut u32,
        ) -> HRESULT;
        pub fn GetSpaceUsed(&self, used: *mut u64, callback: *mut core::ffi::c_void) -> HRESULT;
        pub fn Purge(&self, to_free: u64, callback: *mut core::ffi::c_void) -> HRESULT;
        pub fn ShowProperties(&self, window: HWND) -> HRESULT;
        pub fn Deactivate(&self, flags: *mut u32) -> HRESULT;
    }

    #[interface("02b7e3ba-4db3-11d2-b2d9-00c04f8eec8c")]
    pub unsafe trait IEmptyVolumeCache2: IEmptyVolumeCache {
        pub fn InitializeEx(
            &self,
            key: HKEY,
            volume: PCWSTR,
            key_name: PCWSTR,
            display: *mut PWSTR,
            description: *mut PWSTR,
            button: *mut PWSTR,
            flags: *mut u32,
        ) -> HRESULT;
    }
}

use com::{
    IEmptyVolumeCache, IEmptyVolumeCache2, IEmptyVolumeCacheCallBack,
    IEmptyVolumeCacheCallBack_Impl,
};

/// Answers the handler's progress calls; asks it to stop once cancelled.
#[windows_core::implement(IEmptyVolumeCacheCallBack)]
struct Callback {
    cancel: Cancel,
}

impl Callback {
    fn verdict(&self) -> HRESULT {
        if self.cancel.is_cancelled() {
            E_ABORT
        } else {
            S_OK
        }
    }
}

impl IEmptyVolumeCacheCallBack_Impl for Callback_Impl {
    unsafe fn ScanProgress(&self, _space_used: u64, _flags: u32, _status: PCWSTR) -> HRESULT {
        self.verdict()
    }

    unsafe fn PurgeProgress(
        &self,
        _freed: u64,
        _to_free: u64,
        _flags: u32,
        _status: PCWSTR,
    ) -> HRESULT {
        self.verdict()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Measure,
    Purge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HandlerError {
    /// Not registered on this PC.
    Missing,
    Cancelled,
    Failed(String),
}

fn failed(what: &str, code: HRESULT) -> HandlerError {
    HandlerError::Failed(format!(
        "{what}: {} ({:#010x})",
        windows::core::Error::from(code).message().trim(),
        code.0
    ))
}

fn check(what: &str, code: HRESULT) -> Result<(), HandlerError> {
    match code {
        c if c == E_ABORT => Err(HandlerError::Cancelled),
        c if c.is_err() => Err(failed(what, c)),
        _ => Ok(()),
    }
}

/// Frees a string a handler allocated for its display name and description.
fn free(text: PWSTR) {
    if !text.is_null() {
        // SAFETY: handlers allocate these strings with CoTaskMemAlloc.
        unsafe { CoTaskMemFree(Some(text.0.cast())) };
    }
}

/// The handlers registered on this PC.
pub(crate) fn installed() -> Vec<String> {
    match registry::subkeys(HKEY_LOCAL_MACHINE, ROOT) {
        Ok(names) => names.unwrap_or_default(),
        Err(reason) => {
            log::warn!("cleanup: the Disk Cleanup handlers could not be listed: {reason}");
            Vec::new()
        }
    }
}

/// Measures, or measures and purges, one handler on `volume` (`C:\`).
/// Returns Windows' estimate in bytes. Runs on an STA thread (`on_sta`).
pub(crate) fn handle(
    name: &str,
    volume: &str,
    mode: Mode,
    cancel: Cancel,
) -> Result<u64, HandlerError> {
    let path = format!(r"{ROOT}\{name}");
    let clsid = registry::read_string(HKEY_LOCAL_MACHINE, &path, "")
        .map_err(|reason| HandlerError::Failed(reason.to_string()))?
        .ok_or(HandlerError::Missing)?;
    let key = registry::open(HKEY_LOCAL_MACHINE, &path)
        .map_err(|reason| HandlerError::Failed(reason.to_string()))?
        .ok_or(HandlerError::Missing)?;
    let clsid_text = wide(&clsid);
    let volume = wide(volume);
    let key_name = wide(name);
    // SAFETY: COM calls on a handler created here, on the caller's STA
    // thread. Every out-pointer points to a local; returned strings are
    // freed with CoTaskMemFree.
    unsafe {
        let clsid: GUID = CLSIDFromString(PCWSTR(clsid_text.as_ptr()))
            .map_err(|e| failed("the handler's class id is not valid", e.code()))?;
        let object: windows::core::IUnknown = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| failed("the handler could not be created", e.code()))?;
        let mut display = PWSTR::null();
        let mut description = PWSTR::null();
        let mut button = PWSTR::null();
        let mut flags = 0u32;
        let raw_key: HKEY = key.raw();
        let (cache, code) = match object.cast::<IEmptyVolumeCache2>() {
            Ok(v2) => {
                let code = v2.InitializeEx(
                    raw_key,
                    PCWSTR(volume.as_ptr()),
                    PCWSTR(key_name.as_ptr()),
                    &mut display,
                    &mut description,
                    &mut button,
                    &mut flags,
                );
                (v2.cast::<IEmptyVolumeCache>(), code)
            }
            Err(_) => {
                let cache = object.cast::<IEmptyVolumeCache>();
                let code = match &cache {
                    Ok(cache) => cache.Initialize(
                        raw_key,
                        PCWSTR(volume.as_ptr()),
                        &mut display,
                        &mut description,
                        &mut flags,
                    ),
                    Err(e) => e.code(),
                };
                (cache, code)
            }
        };
        free(display);
        free(description);
        free(button);
        let cache = cache.map_err(|e| failed("the handler has no cleanup interface", e.code()))?;
        // S_FALSE: the handler has nothing to clean on this volume.
        if code == S_FALSE {
            return Ok(0);
        }
        check("the handler could not start", code)?;
        let callback: IEmptyVolumeCacheCallBack = Callback {
            cancel: cancel.clone(),
        }
        .into();
        let mut used = 0u64;
        let result = (|| {
            check(
                "the handler could not measure",
                cache.GetSpaceUsed(&mut used, callback.as_raw()),
            )?;
            if mode == Mode::Purge && used > 0 {
                if cancel.is_cancelled() {
                    return Err(HandlerError::Cancelled);
                }
                check(
                    "the handler could not clean",
                    cache.Purge(used, callback.as_raw()),
                )?;
            }
            Ok(used)
        })();
        let mut out = 0u32;
        let _ = cache.Deactivate(&mut out);
        result
    }
}

/// Runs `work` on a thread of its own in a single-threaded apartment, as
/// the handlers expect, and hands back the result. `Err` when the thread
/// could not start.
pub(crate) fn on_sta<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<mpsc::Receiver<T>> {
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name("cleanup-handler".into())
        .spawn(move || {
            // SAFETY: balanced by CoUninitialize below when it succeeded;
            // the COM objects are dropped inside `work`.
            let entered =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                    .is_ok();
            let result = work();
            if entered {
                // SAFETY: matches the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            let _ = send.send(result);
        })?;
    Ok(receive)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex as TestMutex, MutexGuard};
    use std::thread;

    fn exclusive() -> MutexGuard<'static, ()> {
        static LOCK: TestMutex<()> = TestMutex::new(());
        LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn hold_all() -> Vec<Permit> {
        let cancel = Cancel::new();
        let deadline = Instant::now() + Duration::from_secs(1);
        (0..PARALLEL)
            .filter_map(|_| permit(&cancel, deadline))
            .collect()
    }

    #[test]
    fn a_source_waiting_for_a_slot_gives_up_at_the_deadline() {
        let _exclusive = exclusive();
        let held = hold_all();
        assert_eq!(held.len(), PARALLEL);
        let cancel = Cancel::new();
        let (send, receive) = mpsc::channel();
        let handle = thread::spawn(move || {
            let started = Instant::now();
            let got = permit(&cancel, started + Duration::from_millis(60));
            let _ = send.send((got.is_some(), started.elapsed()));
        });
        let answer = receive.recv_timeout(Duration::from_millis(700));
        drop(held);
        let _ = handle.join();
        let Ok((got, elapsed)) = answer else {
            panic!("the wait did not end at its deadline");
        };
        assert!(!got);
        assert!(elapsed < Duration::from_secs(1));
    }

    #[test]
    fn a_source_waiting_for_a_slot_leaves_when_cancelled() {
        let _exclusive = exclusive();
        let held = hold_all();
        assert_eq!(held.len(), PARALLEL);
        let cancel = Cancel::new();
        let waiter_cancel = cancel.clone();
        let (send, receive) = mpsc::channel();
        let handle = thread::spawn(move || {
            let started = Instant::now();
            let got = permit(&waiter_cancel, started + Duration::from_secs(30));
            let _ = send.send((got.is_some(), started.elapsed()));
        });
        thread::sleep(Duration::from_millis(60));
        cancel.cancel();
        let answer = receive.recv_timeout(Duration::from_millis(700));
        drop(held);
        let _ = handle.join();
        let Ok((got, elapsed)) = answer else {
            panic!("cancelling did not wake the wait");
        };
        assert!(!got);
        assert!(elapsed < Duration::from_secs(1));
    }
}
