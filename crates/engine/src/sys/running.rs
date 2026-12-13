//! The processes running now: image, parent, start time and private memory
//! (the Startup tab's "Now", 15 §5).

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::profile::ProbeResult;

/// One running process. `image` and the times are `None` when Windows does
/// not let even an elevated process query it (protected processes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Running {
    pub(crate) pid: u32,
    pub(crate) parent: u32,
    pub(crate) image: Option<String>,
    /// 100 ns intervals since 1601-01-01 UTC.
    pub(crate) created: Option<u64>,
    pub(crate) private_bytes: Option<u64>,
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        if let Err(error) = unsafe { CloseHandle(self.0) } {
            log::warn!("processes: a handle could not be closed: {error}");
        }
    }
}

fn filetime(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

fn details(pid: u32) -> (Option<String>, Option<u64>, Option<u64>) {
    // SAFETY: limited query access only; the handle is closed by `Owned`.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return (None, None, None);
    };
    let process = Owned(handle);
    let mut buffer = vec![0u16; 1024];
    let mut size = buffer.len() as u32;
    // SAFETY: the buffer holds `size` UTF-16 units; `size` is updated to
    // the length written.
    let image = unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    }
    .ok()
    .map(|()| String::from_utf16_lossy(&buffer[..size as usize]));
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: plain output structures.
    let created =
        unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) }
            .ok()
            .map(|()| filetime(created));
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: the EX2 structure starts with PROCESS_MEMORY_COUNTERS and its
    // size is given in `cb`, as the API documents.
    let private = unsafe {
        GetProcessMemoryInfo(
            process.0,
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    }
    .ok()
    .map(|()| counters.PrivateWorkingSetSize as u64);
    (image, created, private)
}

/// Every process running now.
pub(crate) fn processes() -> ProbeResult<Vec<Running>> {
    // SAFETY: a snapshot of all processes; closed by `Owned`.
    let snapshot = Owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? });
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: `dwSize` is set as the API requires; the entry is reused.
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) }.is_ok();
    while more {
        let pid = entry.th32ProcessID;
        // PID 0 is the idle process and 4 the kernel; neither is an app.
        if pid > 4 {
            let (image, created, private_bytes) = details(pid);
            found.push(Running {
                pid,
                parent: entry.th32ParentProcessID,
                image,
                created,
                private_bytes,
            });
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.0, &mut entry) }.is_ok();
    }
    Ok(found)
}
