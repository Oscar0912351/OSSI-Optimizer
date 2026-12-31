//! Clock offsets of NVIDIA graphics cards through NVML, NVIDIA's documented
//! management library (`nvml.h`, `nvmlDeviceSetClockOffsets`). `nvml.dll`
//! comes with the driver. An offset lasts until Windows restarts; nothing
//! is written to the card itself.

use std::ffi::{c_char, c_void, CStr};
use std::fmt;

use windows::core::{w, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::catalog::ops::ClockDomain;
use crate::profile::UnknownReason;

const OK: i32 = 0;
const NOT_SUPPORTED: i32 = 3;
const NO_PERMISSION: i32 = 4;

/// `NVML_PSTATE_0`: the state a card runs games in.
const PSTATE_0: u32 = 0;

type Device = *mut c_void;

/// `nvmlClockOffset_v1_t`.
#[repr(C)]
#[derive(Default)]
struct ClockOffset {
    version: u32,
    kind: u32,
    pstate: u32,
    offset_mhz: i32,
    min_mhz: i32,
    max_mhz: i32,
}

/// `NVML_STRUCT_VERSION(ClockOffset, 1)`.
const CLOCK_OFFSET_V1: u32 = size_of::<ClockOffset>() as u32 | (1 << 24);

/// `nvmlBAR1Memory_t`.
#[repr(C)]
#[derive(Default)]
struct Bar1 {
    total: u64,
    free: u64,
    used: u64,
}

/// `NVML_CLOCK_GRAPHICS` and `NVML_CLOCK_MEM`.
fn clock_type(domain: ClockDomain) -> u32 {
    match domain {
        ClockDomain::Core => 0,
        ClockDomain::Memory => 2,
    }
}

/// A failed NVML call: its status and what was being done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NvmlError {
    pub status: i32,
    pub what: &'static str,
}

impl fmt::Display for NvmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NVML {} failed ({})", self.what, self.status)
    }
}

impl NvmlError {
    pub fn access_denied(&self) -> bool {
        self.status == NO_PERMISSION
    }
}

impl From<NvmlError> for UnknownReason {
    fn from(error: NvmlError) -> Self {
        UnknownReason::Failed(error.to_string())
    }
}

fn check(status: i32, what: &'static str) -> Result<(), NvmlError> {
    if status == OK {
        Ok(())
    } else {
        Err(NvmlError { status, what })
    }
}

/// One card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Card {
    /// `GPU-…`, stable across restarts.
    pub uuid: String,
    pub name: Option<String>,
}

/// NVML, initialised. Shut down and unloaded when dropped.
pub(crate) struct Nvml {
    module: HMODULE,
    ready: bool,
}

impl Nvml {
    /// `None` when the machine has no NVIDIA driver, or no card it can use.
    pub fn open() -> Result<Option<Self>, NvmlError> {
        // SAFETY: nvml.dll is NVIDIA's library from the driver, in System32.
        let Ok(module) =
            (unsafe { LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) })
        else {
            return Ok(None);
        };
        let mut nvml = Nvml {
            module,
            ready: false,
        };
        type Init = unsafe extern "C" fn() -> i32;
        // SAFETY: `nvmlInit_v2` takes nothing.
        let status = unsafe { nvml.function::<Init>(c"nvmlInit_v2", "Init")?() };
        // 9 driver not loaded, 6 no card found.
        if status == 9 || status == 6 {
            return Ok(None);
        }
        check(status, "Init")?;
        nvml.ready = true;
        Ok(Some(nvml))
    }

    /// # Safety
    /// `F` must be the signature `nvml.h` gives for `name`.
    unsafe fn function<F: Copy>(&self, name: &CStr, what: &'static str) -> Result<F, NvmlError> {
        const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
        // SAFETY: the caller names the right signature.
        unsafe {
            let function =
                GetProcAddress(self.module, PCSTR(name.as_ptr().cast())).ok_or(NvmlError {
                    status: NOT_SUPPORTED,
                    what,
                })?;
            Ok(std::mem::transmute_copy(&function))
        }
    }

    fn text(&self, device: Device, name: &CStr, what: &'static str) -> Result<String, NvmlError> {
        type Text = unsafe extern "C" fn(Device, *mut c_char, u32) -> i32;
        let mut buffer = [0 as c_char; 128];
        // SAFETY: the buffer has the length given; the last byte stays zero.
        unsafe {
            let get = self.function::<Text>(name, what)?;
            check(get(device, buffer.as_mut_ptr(), 127), what)?;
            Ok(CStr::from_ptr(buffer.as_ptr())
                .to_string_lossy()
                .into_owned())
        }
    }

    fn devices(&self) -> Result<Vec<(Card, Device)>, NvmlError> {
        type Count = unsafe extern "C" fn(*mut u32) -> i32;
        type ByIndex = unsafe extern "C" fn(u32, *mut Device) -> i32;
        let mut cards = Vec::new();
        // SAFETY: out-pointers to locals.
        unsafe {
            let mut count = 0;
            let get = self.function::<Count>(c"nvmlDeviceGetCount_v2", "DeviceGetCount")?;
            check(get(&mut count), "DeviceGetCount")?;
            let get =
                self.function::<ByIndex>(c"nvmlDeviceGetHandleByIndex_v2", "DeviceGetHandle")?;
            for index in 0..count {
                let mut device: Device = std::ptr::null_mut();
                check(get(index, &mut device), "DeviceGetHandle")?;
                cards.push((
                    Card {
                        uuid: self.text(device, c"nvmlDeviceGetUUID", "DeviceGetUUID")?,
                        name: self
                            .text(device, c"nvmlDeviceGetName", "DeviceGetName")
                            .ok(),
                    },
                    device,
                ));
            }
        }
        Ok(cards)
    }

    fn offset(&self, device: Device, domain: ClockDomain) -> Result<ClockOffset, NvmlError> {
        type Get = unsafe extern "C" fn(Device, *mut ClockOffset) -> i32;
        let mut info = ClockOffset {
            version: CLOCK_OFFSET_V1,
            kind: clock_type(domain),
            pstate: PSTATE_0,
            ..Default::default()
        };
        // SAFETY: a versioned structure of the documented size.
        unsafe {
            let get = self.function::<Get>(c"nvmlDeviceGetClockOffsets", "GetClockOffsets")?;
            check(get(device, &mut info), "GetClockOffsets")?;
        }
        Ok(info)
    }

    /// The offset every card has now. A card or driver that does not
    /// support offsets, or not one as high as `wanted`, is left out.
    pub fn offsets(&self, domain: ClockDomain, wanted: i32) -> Result<Vec<(Card, i32)>, NvmlError> {
        let mut found = Vec::new();
        for (card, device) in self.devices()? {
            match self.offset(device, domain) {
                Ok(info) if (info.min_mhz..=info.max_mhz).contains(&wanted) => {
                    found.push((card, info.offset_mhz));
                }
                Ok(info) => log::info!(
                    "nvml: {domain:?} offset {wanted} is outside {}..={}",
                    info.min_mhz,
                    info.max_mhz
                ),
                Err(error) if error.status == NOT_SUPPORTED => {}
                Err(error) => return Err(error),
            }
        }
        Ok(found)
    }

    /// The offset of one card, or `None` when it is gone.
    pub fn get(&self, uuid: &str, domain: ClockDomain) -> Result<Option<i32>, NvmlError> {
        match self.devices()?.iter().find(|(card, _)| card.uuid == uuid) {
            Some((_, device)) => Ok(Some(self.offset(*device, domain)?.offset_mhz)),
            None => Ok(None),
        }
    }

    /// Sets the offset of one card. `false` when it is gone. The driver
    /// refuses a value outside the range it gives.
    pub fn set(&self, uuid: &str, domain: ClockDomain, mhz: i32) -> Result<bool, NvmlError> {
        type Set = unsafe extern "C" fn(Device, *mut ClockOffset) -> i32;
        let devices = self.devices()?;
        let Some((_, device)) = devices.iter().find(|(card, _)| card.uuid == uuid) else {
            return Ok(false);
        };
        let mut info = ClockOffset {
            version: CLOCK_OFFSET_V1,
            kind: clock_type(domain),
            pstate: PSTATE_0,
            offset_mhz: mhz,
            ..Default::default()
        };
        // SAFETY: a versioned structure of the documented size.
        unsafe {
            let set = self.function::<Set>(c"nvmlDeviceSetClockOffsets", "SetClockOffsets")?;
            check(set(*device, &mut info), "SetClockOffsets")?;
        }
        Ok(true)
    }

    /// Whether Resizable BAR is on in the firmware for any card: the window
    /// the processor sees is then larger than the classic 256 MB.
    pub fn resizable_bar(&self) -> Result<bool, NvmlError> {
        type Get = unsafe extern "C" fn(Device, *mut Bar1) -> i32;
        for (_, device) in self.devices()? {
            let mut bar = Bar1::default();
            // SAFETY: an out-pointer to the documented structure.
            let status = unsafe {
                self.function::<Get>(c"nvmlDeviceGetBAR1MemoryInfo", "GetBAR1MemoryInfo")?(
                    device, &mut bar,
                )
            };
            if status == NOT_SUPPORTED {
                continue;
            }
            check(status, "GetBAR1MemoryInfo")?;
            if bar.total > 256 << 20 {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        type Shutdown = unsafe extern "C" fn() -> i32;
        // SAFETY: shut down once, after which no handle is used.
        unsafe {
            if self.ready {
                if let Ok(shutdown) = self.function::<Shutdown>(c"nvmlShutdown", "Shutdown") {
                    shutdown();
                }
            }
            let _ = FreeLibrary(self.module);
        }
    }
}
