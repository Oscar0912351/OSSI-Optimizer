//! Radeon driver settings through AMD's ADLX (03 §4.2). `amdadlx64.dll`
//! comes with the Radeon driver. Its C interface is a set of reference
//! counted objects with a table of functions each; the slots below are the
//! order of the `Vtbl` structures in ADLX's open headers (`ISystem.h`,
//! `I3DSettings.h`).

use std::ffi::{c_char, c_void, CStr};
use std::fmt;

use windows::core::{s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::profile::UnknownReason;

const OK: i32 = 0;
const BAD_VER: i32 = 5;
const ADL_INIT_ERROR: i32 = 8;
const NOT_SUPPORTED: i32 = 12;

/// `GPUTYPE_DISCRETE` in `ADLX_GPU_TYPE`.
const DISCRETE: i32 = 2;

// IADLXSystem has no reference count: it is a singleton.
const SYSTEM_GET_GPUS: usize = 1;
const SYSTEM_GET_3D_SETTINGS: usize = 7;
// Every other interface starts with Acquire, Release and QueryInterface.
const RELEASE: usize = 1;
const LIST_SIZE: usize = 3;
const LIST_AT_GPU: usize = 11;
const GPU_TYPE: usize = 5;
const GPU_NAME: usize = 7;
const GPU_PNP: usize = 9;
const SETTINGS_GET_ANTI_LAG: usize = 3;
const ANTI_LAG_IS_SUPPORTED: usize = 3;
const ANTI_LAG_IS_ENABLED: usize = 4;
const ANTI_LAG_SET_ENABLED: usize = 5;

/// `ADLX_MAKE_FULL_VER`.
const fn version(major: u64, minor: u64, release: u64, build: u64) -> u64 {
    (major << 48) | (minor << 32) | (release << 16) | build
}

/// The oldest version with Anti-Lag first, so an older driver accepts it;
/// the headers' own version if the driver asks for a newer one.
const VERSIONS: [u64; 2] = [version(1, 0, 0, 0), version(2, 0, 0, 125)];

type Result_ = i32;
type Interface = *mut c_void;
type Initialize = unsafe extern "C" fn(u64, *mut Interface) -> Result_;
type Terminate = unsafe extern "C" fn() -> Result_;

/// A failed ADLX call: its result and what was being done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdlxError {
    pub result: i32,
    pub what: &'static str,
}

impl fmt::Display for AdlxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ADLX {} failed ({})", self.what, self.result)
    }
}

impl From<AdlxError> for UnknownReason {
    fn from(error: AdlxError) -> Self {
        UnknownReason::Failed(error.to_string())
    }
}

fn check(result: Result_, what: &'static str) -> Result<(), AdlxError> {
    if result == OK {
        Ok(())
    } else {
        Err(AdlxError { result, what })
    }
}

/// The function in slot `index` of an interface's table.
///
/// # Safety
/// `this` must be a live ADLX interface and `F` the signature of that slot.
unsafe fn slot<F: Copy>(this: Interface, index: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<*const c_void>()) };
    // SAFETY: an ADLX interface is a pointer to its table of functions.
    unsafe {
        let table = *(this as *const *const *const c_void);
        std::mem::transmute_copy(&*table.add(index))
    }
}

/// A reference-counted ADLX object, released when dropped.
struct Object(Interface);

impl Drop for Object {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(Interface) -> i32;
        if !self.0.is_null() {
            // SAFETY: we hold one reference to a live object.
            unsafe { slot::<Release>(self.0, RELEASE)(self.0) };
        }
    }
}

/// Calls `get(this, &mut out)` and wraps the result.
///
/// # Safety
/// `index` must be a slot with the signature `(this, *mut Interface)`.
unsafe fn object(this: Interface, index: usize, what: &'static str) -> Result<Object, AdlxError> {
    type Get = unsafe extern "system" fn(Interface, *mut Interface) -> Result_;
    let mut out = std::ptr::null_mut();
    // SAFETY: the caller names the slot; `out` is a valid out-pointer.
    check(unsafe { slot::<Get>(this, index)(this, &mut out) }, what)?;
    if out.is_null() {
        return Err(AdlxError { result: -1, what });
    }
    Ok(Object(out))
}

/// # Safety
/// `index` must be a slot with the signature `(this, *mut *const c_char)`.
unsafe fn text(this: Interface, index: usize, what: &'static str) -> Result<String, AdlxError> {
    type Get = unsafe extern "system" fn(Interface, *mut *const c_char) -> Result_;
    let mut out: *const c_char = std::ptr::null();
    // SAFETY: the string is owned by the object and valid while it lives.
    unsafe {
        check(slot::<Get>(this, index)(this, &mut out), what)?;
        if out.is_null() {
            return Err(AdlxError { result: -1, what });
        }
        Ok(CStr::from_ptr(out).to_string_lossy().into_owned())
    }
}

/// # Safety
/// `index` must be a slot with the signature `(this, *mut u8)`.
unsafe fn flag(this: Interface, index: usize, what: &'static str) -> Result<bool, AdlxError> {
    type Get = unsafe extern "system" fn(Interface, *mut u8) -> Result_;
    let mut out = 0u8;
    // SAFETY: `adlx_bool` is one byte.
    check(unsafe { slot::<Get>(this, index)(this, &mut out) }, what)?;
    Ok(out != 0)
}

/// A Radeon card as ADLX lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RadeonGpu {
    pub pnp: String,
    pub name: Option<String>,
    pub discrete: bool,
    /// `None` when the card or its driver has no Anti-Lag.
    pub anti_lag: Option<bool>,
}

/// ADLX, initialised. Terminated, and the library freed, when dropped.
pub(crate) struct Adlx {
    module: HMODULE,
    terminate: Terminate,
    system: Interface,
}

impl Adlx {
    /// `None` when the machine has no Radeon driver.
    pub fn open() -> Result<Option<Self>, AdlxError> {
        // SAFETY: amdadlx64.dll is AMD's system library from the driver;
        // both exports have these signatures (`ADLX.h`).
        unsafe {
            let Ok(module) =
                LoadLibraryExW(w!("amdadlx64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            else {
                return Ok(None);
            };
            let (Some(init), Some(terminate)) = (
                GetProcAddress(module, s!("ADLXInitialize")),
                GetProcAddress(module, s!("ADLXTerminate")),
            ) else {
                let _ = FreeLibrary(module);
                return Ok(None);
            };
            let init: Initialize = std::mem::transmute(init);
            let terminate: Terminate = std::mem::transmute(terminate);
            let mut result = BAD_VER;
            let mut system = std::ptr::null_mut();
            for version in VERSIONS {
                result = init(version, &mut system);
                if result != BAD_VER {
                    break;
                }
            }
            if result != OK || system.is_null() {
                let _ = FreeLibrary(module);
                return match result {
                    // No AMD graphics driver answering: nothing to set.
                    ADL_INIT_ERROR | NOT_SUPPORTED => Ok(None),
                    _ => Err(AdlxError {
                        result,
                        what: "Initialize",
                    }),
                };
            }
            Ok(Some(Adlx {
                module,
                terminate,
                system,
            }))
        }
    }

    /// Every card ADLX lists, with its Anti-Lag state.
    pub fn gpus(&self) -> Result<Vec<RadeonGpu>, AdlxError> {
        let mut gpus = Vec::new();
        self.each(|gpu, settings| {
            gpus.push(RadeonGpu {
                // SAFETY: slots of IADLXGPU.
                pnp: unsafe { text(gpu, GPU_PNP, "GPU PNPString")? },
                name: unsafe { text(gpu, GPU_NAME, "GPU Name") }.ok(),
                discrete: {
                    type Get = unsafe extern "system" fn(Interface, *mut i32) -> Result_;
                    let mut kind = 0;
                    // SAFETY: `ADLX_GPU_TYPE` is a 32-bit enum.
                    check(
                        unsafe { slot::<Get>(gpu, GPU_TYPE)(gpu, &mut kind) },
                        "GPU Type",
                    )?;
                    kind == DISCRETE
                },
                anti_lag: Self::anti_lag(settings, gpu)?,
            });
            Ok(())
        })?;
        Ok(gpus)
    }

    /// Turns Anti-Lag on or off on the card with this device path.
    pub fn set_anti_lag(&self, pnp: &str, enabled: bool) -> Result<(), AdlxError> {
        let mut found = false;
        self.each(|gpu, settings| {
            // SAFETY: slots of IADLXGPU and IADLX3DSettingsServices.
            let this = unsafe { text(gpu, GPU_PNP, "GPU PNPString")? };
            if !this.eq_ignore_ascii_case(pnp) {
                return Ok(());
            }
            found = true;
            let anti_lag = unsafe { Self::get_anti_lag(settings, gpu)? };
            type Set = unsafe extern "system" fn(Interface, u8) -> Result_;
            // SAFETY: slot of IADLX3DAntiLag.
            check(
                unsafe {
                    slot::<Set>(anti_lag.0, ANTI_LAG_SET_ENABLED)(anti_lag.0, u8::from(enabled))
                },
                "AntiLag SetEnabled",
            )
        })?;
        if found {
            Ok(())
        } else {
            Err(AdlxError {
                result: -1,
                what: "finding the card",
            })
        }
    }

    /// Calls `visit` with each card and the 3D settings service.
    fn each(
        &self,
        mut visit: impl FnMut(Interface, Interface) -> Result<(), AdlxError>,
    ) -> Result<(), AdlxError> {
        // SAFETY: slots of IADLXSystem and IADLXGPUList; every object is
        // released before ADLX is terminated (`Drop` below).
        unsafe {
            let settings = object(self.system, SYSTEM_GET_3D_SETTINGS, "Get3DSettingsServices")?;
            let list = object(self.system, SYSTEM_GET_GPUS, "GetGPUs")?;
            type Size = unsafe extern "system" fn(Interface) -> u32;
            type At = unsafe extern "system" fn(Interface, u32, *mut Interface) -> Result_;
            let size = slot::<Size>(list.0, LIST_SIZE)(list.0);
            for index in 0..size {
                let mut gpu = std::ptr::null_mut();
                check(
                    slot::<At>(list.0, LIST_AT_GPU)(list.0, index, &mut gpu),
                    "GPUList At",
                )?;
                if gpu.is_null() {
                    continue;
                }
                let gpu = Object(gpu);
                visit(gpu.0, settings.0)?;
            }
        }
        Ok(())
    }

    /// # Safety
    /// `settings` and `gpu` must be live objects from this ADLX.
    unsafe fn get_anti_lag(settings: Interface, gpu: Interface) -> Result<Object, AdlxError> {
        type Get = unsafe extern "system" fn(Interface, Interface, *mut Interface) -> Result_;
        let mut out = std::ptr::null_mut();
        // SAFETY: slot of IADLX3DSettingsServices.
        check(
            unsafe { slot::<Get>(settings, SETTINGS_GET_ANTI_LAG)(settings, gpu, &mut out) },
            "GetAntiLag",
        )?;
        if out.is_null() {
            return Err(AdlxError {
                result: -1,
                what: "GetAntiLag",
            });
        }
        Ok(Object(out))
    }

    fn anti_lag(settings: Interface, gpu: Interface) -> Result<Option<bool>, AdlxError> {
        // SAFETY: objects from `each`; slots of IADLX3DAntiLag.
        unsafe {
            let anti_lag = match Self::get_anti_lag(settings, gpu) {
                Ok(anti_lag) => anti_lag,
                Err(AdlxError {
                    result: NOT_SUPPORTED,
                    ..
                }) => return Ok(None),
                Err(error) => return Err(error),
            };
            if !flag(anti_lag.0, ANTI_LAG_IS_SUPPORTED, "AntiLag IsSupported")? {
                return Ok(None);
            }
            Ok(Some(flag(
                anti_lag.0,
                ANTI_LAG_IS_ENABLED,
                "AntiLag IsEnabled",
            )?))
        }
    }
}

impl Drop for Adlx {
    fn drop(&mut self) {
        // SAFETY: every object from this ADLX is released by now; the
        // library is freed after ADLX is terminated.
        unsafe {
            let result = (self.terminate)();
            if result != OK {
                log::warn!("ADLX did not terminate cleanly ({result})");
            }
            let _ = FreeLibrary(self.module);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read only: lists the Radeon cards and their Anti-Lag state where
    /// there is a Radeon driver.
    #[test]
    fn radeon_cards_can_be_listed_where_there_is_a_driver() {
        let Some(adlx) = Adlx::open().unwrap() else {
            eprintln!("skipped: no Radeon driver");
            return;
        };
        for gpu in adlx.gpus().unwrap() {
            eprintln!("{gpu:?}");
        }
    }
}
