//! Who signed a file: the verified signer of its embedded Authenticode
//! signature. Revocation is not checked and only cached URLs are used, so
//! the check never goes to the network (01 §1).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE,
    WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};

use super::wmi::ComScope;
use super::{clean, from_wide, wide};

/// One verified file, keyed by its size and write time: a file that did not
/// change cannot change its signer, so verifying it again would only read the
/// same bytes from disk.
struct Verified {
    length: u64,
    modified: Option<SystemTime>,
    signer: Option<String>,
}

/// Kept for the life of the process. Bounded, so a long session cannot grow
/// without end.
const CACHE_LIMIT: usize = 4096;

fn cache() -> &'static Mutex<HashMap<String, Verified>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Verified>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn cached(path: &str, length: u64, modified: Option<SystemTime>) -> Option<Option<String>> {
    let cache = cache().lock().ok()?;
    let entry = cache.get(path)?;
    (entry.length == length && entry.modified == modified).then(|| entry.signer.clone())
}

fn remember(path: &str, length: u64, modified: Option<SystemTime>, signer: &Option<String>) {
    let Ok(mut cache) = cache().lock() else {
        return;
    };
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(
        path.to_owned(),
        Verified {
            length,
            modified,
            signer: signer.clone(),
        },
    );
}

/// The signer's display name (for example `Microsoft Windows` or `Valve
/// Corp.`), or `None` when the file has no valid embedded signature. Files
/// signed only through a Windows catalogue have no embedded signature.
pub(crate) fn signer(path: &str) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    let (length, modified) = (metadata.len(), metadata.modified().ok());
    if let Some(hit) = cached(path, length, modified) {
        return hit;
    }
    let name = verify(path);
    remember(path, length, modified, &name);
    name
}

/// Cap on parallel verifications: WinVerifyTrust reads and parses each file,
/// so more threads than cores mostly adds disk contention, and one scan should
/// not take over a many-core machine.
const MAX_VERIFY_THREADS: usize = 8;

/// The signer of each path, in the same order. A path that appears more than
/// once is verified once. Two or more distinct files are verified on a small
/// thread pool, so a list takes about as long as its slowest file instead of
/// the sum of all of them.
pub(crate) fn signers(paths: &[String]) -> Vec<Option<String>> {
    let mut unique: Vec<&str> = Vec::new();
    let mut slots: HashMap<&str, usize> = HashMap::new();
    for path in paths {
        slots.entry(path.as_str()).or_insert_with(|| {
            unique.push(path.as_str());
            unique.len() - 1
        });
    }
    let results = verify_all(&unique);
    paths
        .iter()
        .map(|path| {
            slots
                .get(path.as_str())
                .and_then(|&slot| results.get(slot))
                .cloned()
                .flatten()
        })
        .collect()
}

fn verify_all(unique: &[&str]) -> Vec<Option<String>> {
    if unique.len() <= 1 {
        return unique.iter().map(|path| signer(path)).collect();
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_VERIFY_THREADS)
        .min(unique.len());
    if threads <= 1 {
        return unique.iter().map(|path| signer(path)).collect();
    }
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Option<String>>>> = Mutex::new(vec![None; unique.len()]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let _com = ComScope::enter();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = unique.get(index) else {
                        break;
                    };
                    let name = signer(path);
                    if let Ok(mut guard) = results.lock() {
                        guard[index] = Some(name);
                    }
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .into_iter()
        .map(Option::flatten)
        .collect()
}

/// The verification itself.
fn verify(path: &str) -> Option<String> {
    let path = wide(path);
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: HANDLE::default(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let no_ui = HWND(INVALID_HANDLE_VALUE.0);
    // SAFETY: `data` and `file` live across both calls; the state opened by
    // the verify call is closed by the second call.
    unsafe {
        let result = WinVerifyTrust(no_ui, &mut action, (&raw mut data).cast());
        let name = if result == 0 {
            signer_name(data.hWVTStateData)
        } else {
            None
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(no_ui, &mut action, (&raw mut data).cast());
        name
    }
}

/// # Safety
/// `state` must be the state of a successful verification that is still open.
unsafe fn signer_name(state: HANDLE) -> Option<String> {
    // SAFETY: guaranteed by the caller; every pointer is checked for null
    // before it is followed.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return None;
        }
        let certificate = (*(*signer).pasCertChain).pCert;
        if certificate.is_null() {
            return None;
        }
        let mut buffer = [0u16; 256];
        let length = CertGetNameStringW(
            certificate,
            CERT_NAME_SIMPLE_DISPLAY_TYPE,
            0,
            None,
            Some(&mut buffer),
        );
        if length <= 1 {
            return None;
        }
        clean(&from_wide(&buffer))
    }
}
