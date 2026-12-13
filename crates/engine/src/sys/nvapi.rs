//! NVIDIA driver settings through NVAPI's driver settings database (DRS,
//! 03 §4.2). Only DWORD settings in the base profile, the global profile
//! every game starts from, the one NVIDIA Profile Inspector and the control
//! panel's global settings write. `nvapi64.dll` comes with the driver and
//! exports one function, `nvapi_QueryInterface`, that hands out the others
//! by id (`nvapi_interface.h` in NVIDIA's open NVAPI headers).

use std::ffi::c_void;
use std::fmt;

use windows::core::{s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

use crate::profile::UnknownReason;

const OK: i32 = 0;
const NVIDIA_DEVICE_NOT_FOUND: i32 = -6;
const INVALID_USER_PRIVILEGE: i32 = -137;
const SETTING_NOT_FOUND: i32 = -160;

const INITIALIZE: u32 = 0x0150_E828;
const UNLOAD: u32 = 0xD22B_DD7E;
const CREATE_SESSION: u32 = 0x0694_D52E;
const DESTROY_SESSION: u32 = 0xDAD9_CFF8;
const LOAD_SETTINGS: u32 = 0x375D_BD6B;
const SAVE_SETTINGS: u32 = 0xFCBC_7E14;
const GET_BASE_PROFILE: u32 = 0xDA84_66A0;
const GET_SETTING: u32 = 0x73BF_8338;
const SET_SETTING: u32 = 0x577D_D202;
const DELETE_PROFILE_SETTING: u32 = 0xE4A2_6362;
// The documented calls above only know the settings NVIDIA publishes in
// `NvApiDriverSettings.h`; Low Latency Mode's Ultra settings are not among
// them and give `NVAPI_SETTING_NOT_FOUND`. The driver's extended entry
// points take any setting it has. NVIDIA Profile Inspector uses the same
// ids, with the documented ones as fallback (`NvapiDrsWrapper.cs`).
const GET_SETTING_EX: u32 = 0xEA99_498D;
const SET_SETTING_EX: u32 = 0x8A2C_F5F5;
const DELETE_PROFILE_SETTING_EX: u32 = 0xD20D_29DF;

const DWORD_TYPE: u32 = 0;
/// `NVDRS_CURRENT_PROFILE_LOCATION`: the value is in the profile asked for.
const CURRENT_PROFILE: u32 = 0;

/// `NVDRS_SETTING_V1` under `#pragma pack(4)`: both unions are 4100 bytes
/// (the binary form), so every field is a 32-bit word.
#[repr(C)]
struct Setting {
    version: u32,
    name: [u16; 2048],
    id: u32,
    kind: u32,
    location: u32,
    is_current_predefined: u32,
    is_predefined_valid: u32,
    predefined: [u32; 1025],
    current: [u32; 1025],
}

const _: () = assert!(size_of::<Setting>() == 12320);
/// `MAKE_NVAPI_VERSION(NVDRS_SETTING_V1, 1)`.
const SETTING_VERSION: u32 = size_of::<Setting>() as u32 | (1 << 16);

impl Setting {
    fn new(id: u32) -> Box<Self> {
        Box::new(Setting {
            version: SETTING_VERSION,
            name: [0; 2048],
            id,
            kind: DWORD_TYPE,
            location: CURRENT_PROFILE,
            is_current_predefined: 0,
            is_predefined_valid: 0,
            predefined: [0; 1025],
            current: [0; 1025],
        })
    }
}

type QueryInterface = unsafe extern "C" fn(u32) -> *mut c_void;
type Status = i32;
type Session = *mut c_void;
type Profile = *mut c_void;

/// A failed NVAPI call: its status and what was being done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NvError {
    pub status: i32,
    pub what: &'static str,
}

impl fmt::Display for NvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NVAPI {} failed ({})", self.what, self.status)
    }
}

impl NvError {
    pub fn access_denied(&self) -> bool {
        self.status == INVALID_USER_PRIVILEGE
    }
}

impl From<NvError> for UnknownReason {
    fn from(error: NvError) -> Self {
        if error.access_denied() && !super::token::is_elevated() {
            UnknownReason::NeedsElevation
        } else {
            UnknownReason::Failed(error.to_string())
        }
    }
}

fn check(status: Status, what: &'static str) -> Result<(), NvError> {
    if status == OK {
        Ok(())
    } else {
        Err(NvError { status, what })
    }
}

/// A setting as the base profile holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Value {
    /// What the driver uses: ours, the user's or NVIDIA's predefined one.
    pub current: u32,
    /// Set by a user or a program in the base profile itself, not
    /// predefined by NVIDIA and not inherited.
    pub own: bool,
}

/// An open DRS session on the base profile. Closed, and NVAPI unloaded,
/// when dropped.
pub(crate) struct Drs {
    module: HMODULE,
    query: QueryInterface,
    session: Session,
    profile: Profile,
}

impl Drs {
    /// Opens the driver's settings. `None` when the machine has no NVIDIA
    /// driver.
    pub fn open() -> Result<Option<Self>, NvError> {
        // SAFETY: nvapi64.dll is NVIDIA's system library from the driver;
        // its only export has this signature.
        let (module, query) = unsafe {
            let Ok(module) = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
            else {
                return Ok(None);
            };
            let Some(function) = GetProcAddress(module, s!("nvapi_QueryInterface")) else {
                let _ = FreeLibrary(module);
                return Ok(None);
            };
            let query: QueryInterface = std::mem::transmute(function);
            (module, query)
        };
        let mut drs = Drs {
            module,
            query,
            session: std::ptr::null_mut(),
            profile: std::ptr::null_mut(),
        };
        type Init = unsafe extern "C" fn() -> Status;
        // SAFETY: `NvAPI_Initialize` takes nothing.
        let status = unsafe { drs.function::<Init>(INITIALIZE, "Initialize")?() };
        if status == NVIDIA_DEVICE_NOT_FOUND {
            return Ok(None);
        }
        check(status, "Initialize")?;
        type Create = unsafe extern "C" fn(*mut Session) -> Status;
        type Load = unsafe extern "C" fn(Session) -> Status;
        type Base = unsafe extern "C" fn(Session, *mut Profile) -> Status;
        // SAFETY: out-pointers to fields of `drs`, which outlives the calls.
        unsafe {
            let create = drs.function::<Create>(CREATE_SESSION, "DRS_CreateSession")?;
            check(create(&mut drs.session), "DRS_CreateSession")?;
            let load = drs.function::<Load>(LOAD_SETTINGS, "DRS_LoadSettings")?;
            check(load(drs.session), "DRS_LoadSettings")?;
            let base = drs.function::<Base>(GET_BASE_PROFILE, "DRS_GetBaseProfile")?;
            check(base(drs.session, &mut drs.profile), "DRS_GetBaseProfile")?;
        }
        Ok(Some(drs))
    }

    /// # Safety
    /// `F` must be the signature NVAPI documents for `id`.
    unsafe fn function<F: Copy>(&self, id: u32, what: &'static str) -> Result<F, NvError> {
        const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
        // SAFETY: the caller names the right signature; a null pointer is
        // an unknown id and is refused before the cast.
        unsafe {
            let pointer = (self.query)(id);
            if pointer.is_null() {
                return Err(NvError { status: -1, what });
            }
            Ok(std::mem::transmute_copy(&pointer))
        }
    }

    /// A DWORD setting in the base profile. `None` when neither the profile
    /// nor NVIDIA's predefined values set it.
    pub fn get(&self, id: u32) -> Result<Option<Value>, NvError> {
        type Get = unsafe extern "C" fn(Session, Profile, u32, *mut Setting) -> Status;
        type GetEx = unsafe extern "C" fn(Session, Profile, u32, *mut Setting, *mut u32) -> Status;
        let mut setting = Setting::new(id);
        // SAFETY: a versioned output structure of the documented size; the
        // extended call has one more output word.
        let status = unsafe {
            match self.function::<GetEx>(GET_SETTING_EX, "DRS_GetSetting") {
                Ok(get) => {
                    let mut extra = 0;
                    get(self.session, self.profile, id, &mut *setting, &mut extra)
                }
                Err(_) => self.function::<Get>(GET_SETTING, "DRS_GetSetting")?(
                    self.session,
                    self.profile,
                    id,
                    &mut *setting,
                ),
            }
        };
        if status == SETTING_NOT_FOUND {
            return Ok(None);
        }
        check(status, "DRS_GetSetting")?;
        if setting.kind != DWORD_TYPE {
            return Err(NvError {
                status: -1,
                what: "DRS_GetSetting (not a DWORD)",
            });
        }
        Ok(Some(Value {
            current: setting.current[0],
            own: setting.location == CURRENT_PROFILE && setting.is_current_predefined == 0,
        }))
    }

    /// Sets a DWORD in the base profile and saves it.
    pub fn set(&self, id: u32, value: u32) -> Result<(), NvError> {
        type Set = unsafe extern "C" fn(Session, Profile, *mut Setting) -> Status;
        type SetEx = unsafe extern "C" fn(Session, Profile, *mut Setting, u32, u32) -> Status;
        let mut setting = Setting::new(id);
        setting.current[0] = value;
        // SAFETY: a versioned input structure of the documented size; the
        // extended call takes two more words, both zero.
        let status = unsafe {
            match self.function::<SetEx>(SET_SETTING_EX, "DRS_SetSetting") {
                Ok(set) => set(self.session, self.profile, &mut *setting, 0, 0),
                Err(_) => self.function::<Set>(SET_SETTING, "DRS_SetSetting")?(
                    self.session,
                    self.profile,
                    &mut *setting,
                ),
            }
        };
        check(status, "DRS_SetSetting")?;
        self.save()
    }

    /// Removes the base profile's own value, so NVIDIA's predefined one (or
    /// none) applies again, and saves.
    pub fn delete(&self, id: u32) -> Result<(), NvError> {
        type Delete = unsafe extern "C" fn(Session, Profile, u32) -> Status;
        // SAFETY: handles from this session; both calls take the same.
        let status = unsafe {
            self.function::<Delete>(DELETE_PROFILE_SETTING_EX, "DRS_DeleteProfileSetting")
                .or_else(|_| {
                    self.function::<Delete>(DELETE_PROFILE_SETTING, "DRS_DeleteProfileSetting")
                })?(self.session, self.profile, id)
        };
        if status != SETTING_NOT_FOUND {
            check(status, "DRS_DeleteProfileSetting")?;
        }
        self.save()
    }

    fn save(&self) -> Result<(), NvError> {
        type Save = unsafe extern "C" fn(Session) -> Status;
        // SAFETY: the session handle from this session.
        let status =
            unsafe { self.function::<Save>(SAVE_SETTINGS, "DRS_SaveSettings")?(self.session) };
        check(status, "DRS_SaveSettings")
    }
}

impl Drop for Drs {
    fn drop(&mut self) {
        type Destroy = unsafe extern "C" fn(Session) -> Status;
        type Unload = unsafe extern "C" fn() -> Status;
        // SAFETY: the session is ours and destroyed once; NVAPI is unloaded
        // after it and the library freed last.
        unsafe {
            if !self.session.is_null() {
                if let Ok(destroy) = self.function::<Destroy>(DESTROY_SESSION, "DRS_DestroySession")
                {
                    destroy(self.session);
                }
            }
            if let Ok(unload) = self.function::<Unload>(UNLOAD, "Unload") {
                unload();
            }
            let _ = FreeLibrary(self.module);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read only: opens the base profile when this machine has an NVIDIA
    /// driver and reads Low Latency Mode's settings.
    #[test]
    fn the_base_profile_can_be_read_where_there_is_a_driver() {
        let Some(drs) = Drs::open().unwrap() else {
            eprintln!("skipped: no NVIDIA driver");
            return;
        };
        for id in [0x007B_A09E, 0x1083_5000, 0x0005_F543] {
            eprintln!("{id:#010x}: {:?}", drs.get(id).unwrap());
        }
    }
}
