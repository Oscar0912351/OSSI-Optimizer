//! Startup apps as Windows lists them under Settings > Apps > Startup
//! (04 §9): the Run keys and the Startup folders, with the enabled state
//! Windows keeps under `StartupApproved`. Packaged apps' startup tasks are
//! not read (see DECISIONS, fase 3).
//!
//! Never offered, and therefore not returned (04 §9, A25, tightened in
//! phase 4, see DECISIONS):
//! - Windows' own entries and security products.
//! - Programs from the publisher of an installed sound, display or input
//!   driver.
//! - Programs from the publisher of an installed third-party service or
//!   kernel driver, or in the same folder as one: anti-cheat, VPNs and
//!   device software keep working.
//! - Programs without a valid signature: what cannot be recognised is not
//!   turned off.

use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    GUID_DEVCLASS_DISPLAY, GUID_DEVCLASS_HIDCLASS, GUID_DEVCLASS_KEYBOARD, GUID_DEVCLASS_MEDIA,
    GUID_DEVCLASS_MOUSE,
};
use windows::Win32::Devices::Properties::DEVPKEY_Device_DriverProvider;
use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, HKEY_USERS};
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup};

use crate::catalog::ops::{OpRead, OpValue, StartupEntry, StartupLocation, Target};
use crate::profile::security::SECURITY_CENTER;
use crate::profile::user::InteractiveUser;
use crate::profile::ProbeResult;
use crate::sys::devices::DeviceSet;
use crate::sys::registry::{self, RegValue};
use crate::sys::wmi::Wmi;
use crate::sys::{shell, signature};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
pub(super) const APPROVED: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";

/// Why All in never turns an entry off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    Unsigned,
    Windows,
    Security,
    Driver,
    Service,
}

impl Kept {
    fn text(self) -> &'static str {
        match self {
            Kept::Unsigned => "no valid signature",
            Kept::Windows => "part of Windows",
            Kept::Security => "a security product",
            Kept::Driver => "from the publisher of a sound, display or input driver",
            Kept::Service => "belongs to a service or driver",
        }
    }
}

/// The service and device lists barely change while the app runs, and
/// reading them means opening every third-party service's file. Kept briefly,
/// so a program installed meanwhile is still seen.
const EXCEPTIONS_TTL: Duration = Duration::from_secs(60);

fn shared() -> &'static Mutex<Option<(Instant, Exceptions)>> {
    static SHARED: OnceLock<Mutex<Option<(Instant, Exceptions)>>> = OnceLock::new();
    SHARED.get_or_init(Default::default)
}

/// What makes an entry one that is never turned off.
#[derive(Clone)]
struct Exceptions {
    windows_dir: String,
    security_dirs: Vec<String>,
    driver_publishers: Vec<String>,
    /// Signers of third-party services and kernel drivers.
    service_publishers: Vec<String>,
    /// Folders of third-party services and kernel drivers.
    service_dirs: Vec<String>,
}

/// The file a service's `ImagePath` points at, with Windows' own prefixes
/// resolved. `None` for paths relative to the Windows folder.
pub(crate) fn service_file(image_path: &str, windows_dir: &str) -> Option<String> {
    let text = image_path.trim();
    let text = text.strip_prefix(r"\??\").unwrap_or(text);
    // Unquoted paths with spaces end at the program's extension.
    let end = [b".exe".as_slice(), b".sys".as_slice()]
        .iter()
        .filter_map(|ext| suffix_end(text, ext))
        .min();
    let path = match end {
        Some(end) if !text.starts_with('"') => text[..end].to_owned(),
        _ => program(text)?,
    };
    let path = path.as_str();
    let lowered = path.to_lowercase();
    if let Some(rest) = lowered.strip_prefix(r"\systemroot\") {
        return Some(format!("{windows_dir}{rest}"));
    }
    // `System32\drivers\x.sys` and similar are relative to the Windows folder.
    let absolute = path.len() > 2 && path.as_bytes()[1] == b':';
    absolute.then(|| shell::expand(path))
}

/// A folder deep enough to belong to one product, such as
/// `c:\program files\riot vanguard\`, never `c:\program files\` itself.
fn product_folder(path: &str) -> Option<String> {
    parent(path).filter(|p| p.trim_end_matches('\\').matches('\\').count() >= 2)
}

fn lower(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

/// A company name without punctuation and legal suffixes, so that
/// `NVIDIA Corporation` and `NVIDIA` compare equal.
pub(crate) fn company(name: &str) -> String {
    const SUFFIXES: [&str; 13] = [
        "corporation",
        "corp",
        "incorporated",
        "inc",
        "limited",
        "ltd",
        "co",
        "llc",
        "gmbh",
        "ag",
        "sa",
        "bv",
        "plc",
    ];
    let cleaned: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut words: Vec<&str> = cleaned.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| SUFFIXES.contains(w)) {
        words.pop();
    }
    words.join(" ")
}

fn parent(path: &str) -> Option<String> {
    Path::new(path)
        .parent()
        .and_then(Path::to_str)
        .filter(|p| !p.is_empty())
        .map(|p| format!("{}\\", lower(p).trim_end_matches('\\')))
}

impl Exceptions {
    /// The list read less than a minute ago, or a fresh one. A freshly
    /// installed program then shows up within a minute, while opening the
    /// tab again costs no disk reads.
    fn shared(wmi: Option<&Wmi>) -> Self {
        let Ok(mut cache) = shared().lock() else {
            return Self::read(wmi);
        };
        if let Some((at, exceptions)) = cache.as_ref() {
            if at.elapsed() < EXCEPTIONS_TTL {
                return exceptions.clone();
            }
        }
        let exceptions = Self::read(wmi);
        *cache = Some((Instant::now(), exceptions.clone()));
        exceptions
    }

    fn read(wmi: Option<&Wmi>) -> Self {
        let windows_dir = format!(
            "{}\\",
            lower(&shell::expand("%SystemRoot%")).trim_end_matches('\\')
        );
        let security_dirs = wmi
            .map(|wmi| {
                wmi.query(
                    SECURITY_CENTER,
                    "SELECT pathToSignedProductExe, pathToSignedReportingExe FROM AntiVirusProduct",
                )
                .unwrap_or_else(|reason| {
                    log::warn!("scan: security products could not be read: {reason}");
                    Vec::new()
                })
            })
            .unwrap_or_default()
            .iter()
            .flat_map(|row| {
                ["pathToSignedProductExe", "pathToSignedReportingExe"]
                    .into_iter()
                    .filter_map(|name| row.string(name).ok().flatten())
                    .collect::<Vec<_>>()
            })
            .filter(|path| !path.to_lowercase().starts_with("windowsdefender://"))
            .filter_map(|path| parent(&shell::expand(&path)))
            .collect();
        let mut driver_publishers = Vec::new();
        for class in [
            GUID_DEVCLASS_MEDIA,
            GUID_DEVCLASS_DISPLAY,
            GUID_DEVCLASS_HIDCLASS,
            GUID_DEVCLASS_MOUSE,
            GUID_DEVCLASS_KEYBOARD,
        ] {
            let Ok(set) = DeviceSet::class(&class) else {
                continue;
            };
            for device in set.devices().unwrap_or_default() {
                for provider in device
                    .strings(&DEVPKEY_Device_DriverProvider)
                    .unwrap_or_default()
                {
                    let name = company(&provider);
                    // Windows' in-box drivers would match every Microsoft app.
                    if !name.is_empty() && !name.starts_with("microsoft") {
                        driver_publishers.push(name);
                    }
                }
            }
        }
        driver_publishers.sort();
        driver_publishers.dedup();
        let (service_publishers, service_dirs) = services(&windows_dir);
        Self {
            windows_dir,
            security_dirs,
            driver_publishers,
            service_publishers,
            service_dirs,
        }
    }

    #[cfg(test)]
    fn keeps(&self, program: Option<&str>, publisher: Option<&str>) -> bool {
        self.kept_because(program, publisher).is_some()
    }

    /// Why an entry is never offered, or `None` when it is.
    fn kept_because(&self, program: Option<&str>, publisher: Option<&str>) -> Option<Kept> {
        if let Some(program) = program.map(lower) {
            if program.starts_with(&self.windows_dir) {
                return Some(Kept::Windows);
            }
            if self.security_dirs.iter().any(|d| program.starts_with(d)) {
                return Some(Kept::Security);
            }
            if self.service_dirs.iter().any(|d| program.starts_with(d)) {
                return Some(Kept::Service);
            }
        }
        // Without a valid signature the program cannot be recognised, so it
        // is never offered (A25, see DECISIONS fase 4).
        let Some(publisher) = publisher else {
            return Some(Kept::Unsigned);
        };
        if publisher == "Microsoft Windows" {
            return Some(Kept::Windows);
        }
        let publisher = company(publisher);
        if self.driver_publishers.contains(&publisher) {
            return Some(Kept::Driver);
        }
        self.service_publishers
            .contains(&publisher)
            .then_some(Kept::Service)
    }
}

/// Signers and folders of the services and kernel drivers installed outside
/// the Windows folder. Microsoft's own are left out, or every Microsoft app
/// would be kept.
fn services(windows_dir: &str) -> (Vec<String>, Vec<String>) {
    let names = registry::subkeys(HKEY_LOCAL_MACHINE, SERVICES)
        .unwrap_or_else(|reason| {
            log::warn!("scan: services could not be read: {reason}");
            None
        })
        .unwrap_or_default();
    let mut publishers = Vec::new();
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for name in names {
        let path = format!(r"{SERVICES}\{name}");
        let image = match registry::read_value(HKEY_LOCAL_MACHINE, &path, "ImagePath") {
            Ok(Some(RegValue::String(text) | RegValue::ExpandString(text))) => text,
            _ => continue,
        };
        let Some(file) = service_file(&image, windows_dir) else {
            continue;
        };
        let file_lower = lower(&file);
        if file_lower.starts_with(windows_dir) || !Path::new(&file).is_file() {
            continue;
        }
        files.push(file);
    }
    // Each signature check reads the file and its certificate chain; run them
    // together so the list costs one file's time instead of all of them.
    let signers = signature::signers(&files);
    for (file, signer) in files.into_iter().zip(signers) {
        if signer
            .as_deref()
            .is_some_and(|s| company(s).starts_with("microsoft"))
        {
            continue;
        }
        if let Some(signer) = signer {
            publishers.push(company(&signer));
        }
        if let Some(folder) = product_folder(&file) {
            dirs.push(folder);
        }
    }
    publishers.sort();
    publishers.dedup();
    dirs.sort();
    dirs.dedup();
    (publishers, dirs)
}

impl Exceptions {
    #[cfg(test)]
    fn empty() -> Self {
        Self {
            windows_dir: r"c:\windows\".into(),
            security_dirs: Vec::new(),
            driver_publishers: Vec::new(),
            service_publishers: Vec::new(),
            service_dirs: Vec::new(),
        }
    }
}

/// The end of an ASCII suffix, matched without regard to ASCII case on the
/// original text. Lowercasing first would shift byte positions for
/// characters such as `İ` and `K`.
fn suffix_end(text: &str, suffix: &[u8]) -> Option<usize> {
    let bytes = text.as_bytes();
    for (start, _) in text.char_indices() {
        let end = start.checked_add(suffix.len())?;
        if bytes
            .get(start..end)
            .is_some_and(|part| part.eq_ignore_ascii_case(suffix))
        {
            return Some(end);
        }
    }
    None
}

/// The program a Run command starts: the quoted part, or everything up to
/// and including `.exe`, or the first word.
pub(crate) fn program(command: &str) -> Option<String> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest
            .split('"')
            .next()
            .map(str::to_owned)
            .filter(|p| !p.is_empty());
    }
    if let Some(end) = suffix_end(command, b".exe") {
        return Some(command[..end].to_owned());
    }
    command.split_whitespace().next().map(str::to_owned)
}

/// Windows keeps a 12-byte value per disabled or re-enabled entry; an odd
/// first byte means disabled. No value means enabled.
pub(crate) fn approved(value: Option<&RegValue>) -> bool {
    match value {
        Some(RegValue::Binary(bytes)) => bytes.first().is_none_or(|b| b % 2 == 0),
        _ => true,
    }
}

struct Source {
    location: StartupLocation,
    approved_root: HKEY,
    approved_key: String,
}

fn approvals(source: &Source) -> Vec<(String, RegValue)> {
    registry::values(source.approved_root, &source.approved_key)
        .unwrap_or_else(|reason| {
            log::warn!("scan: startup approvals could not be read: {reason}");
            None
        })
        .unwrap_or_default()
}

/// One startup app as Windows lists it, also those All in never turns off
/// (the Startup tab, 15 §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) entry: StartupEntry,
    /// The program the entry starts, when it can be resolved.
    pub(crate) program: Option<String>,
    pub(crate) enabled: bool,
    /// Why All in never turns it off (04 §9), or `None` when it may.
    pub(crate) kept: Option<Kept>,
}

/// A startup entry whose program signer is not resolved yet.
struct Pending {
    name: String,
    display: String,
    program: Option<String>,
    /// Index in the batch's signer list, or `None` when the program is
    /// missing or not a file (and therefore unsigned).
    signer_slot: Option<usize>,
}

impl Pending {
    fn new(
        name: String,
        display: String,
        program: Option<String>,
        paths: &mut Vec<String>,
    ) -> Self {
        let signer_slot = program
            .as_deref()
            .filter(|p| Path::new(p).is_file())
            .map(|p| {
                paths.push(p.to_owned());
                paths.len() - 1
            });
        Self {
            name,
            display,
            program,
            signer_slot,
        }
    }
}

/// Resolve every pending entry's signer in one parallel batch, then build the
/// listed entries in the same order.
fn listed_all(
    source: &Source,
    approvals: &[(String, RegValue)],
    pending: Vec<Pending>,
    paths: &[String],
    exceptions: &Exceptions,
) -> Vec<Listed> {
    let mut verified = signature::signers(paths);
    pending
        .into_iter()
        .map(
            |Pending {
                 name,
                 display,
                 program,
                 signer_slot,
             }| {
                let publisher =
                    signer_slot.and_then(|slot| verified.get_mut(slot).and_then(Option::take));
                entry(
                    source, approvals, &name, &display, program, publisher, exceptions,
                )
            },
        )
        .collect()
}

fn entry(
    source: &Source,
    approvals: &[(String, RegValue)],
    name: &str,
    display: &str,
    program: Option<String>,
    publisher: Option<String>,
    exceptions: &Exceptions,
) -> Listed {
    let kept = exceptions.kept_because(program.as_deref(), publisher.as_deref());
    let state = approvals
        .iter()
        .find(|(value, _)| value.eq_ignore_ascii_case(name))
        .map(|(_, v)| v);
    Listed {
        entry: StartupEntry {
            id: format!("{}:{name}", source.location.code()),
            name: display.to_owned(),
            location: source.location,
            publisher,
        },
        program,
        enabled: approved(state),
        kept,
    }
}

fn run_entries(
    root: HKEY,
    key: &str,
    source: &Source,
    exceptions: &Exceptions,
) -> ProbeResult<Vec<Listed>> {
    let approvals = approvals(source);
    let values = registry::values(root, key)?.unwrap_or_default();
    let mut pending = Vec::new();
    let mut paths = Vec::new();
    for (name, value) in values {
        let command = match value {
            RegValue::String(c) => c,
            RegValue::ExpandString(c) => shell::expand(&c),
            _ => continue,
        };
        let program = program(&command);
        pending.push(Pending::new(name.clone(), name, program, &mut paths));
    }
    Ok(listed_all(source, &approvals, pending, &paths, exceptions))
}

/// The program a file in a Startup folder starts: a shortcut's target, or
/// the file itself.
fn folder_program(path: &Path) -> Option<String> {
    let full = path.to_str()?.to_owned();
    let is_link = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    if is_link {
        shell::link_target(&full).ok().flatten()
    } else {
        Some(full)
    }
}

fn folder_entries(folder: &str, source: &Source, exceptions: &Exceptions) -> Vec<Listed> {
    let approvals = approvals(source);
    let Ok(files) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut pending = Vec::new();
    let mut paths = Vec::new();
    for file in files.flatten() {
        let path = file.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if name.eq_ignore_ascii_case("desktop.ini") || !path.is_file() {
            continue;
        }
        let Some(display) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        pending.push(Pending::new(
            name,
            display,
            folder_program(&path),
            &mut paths,
        ));
    }
    listed_all(source, &approvals, pending, &paths, exceptions)
}

/// The `StartupApproved` key and root an entry's state is kept under, for
/// the interactive user `sid`.
pub(crate) fn approved_key(location: StartupLocation, sid: &str) -> (HKEY, String) {
    let kind = match location {
        StartupLocation::RunUser | StartupLocation::RunMachine => "Run",
        StartupLocation::RunMachine32 => "Run32",
        StartupLocation::FolderUser | StartupLocation::FolderCommon => "StartupFolder",
    };
    match location {
        StartupLocation::RunUser | StartupLocation::FolderUser => {
            (HKEY_USERS, format!(r"{sid}\{APPROVED}\{kind}"))
        }
        _ => (HKEY_LOCAL_MACHINE, format!(r"{APPROVED}\{kind}")),
    }
}

/// Whether the entry `name` is still in its Run key or Startup folder.
pub(crate) fn exists(location: StartupLocation, name: &str, sid: &str) -> ProbeResult<bool> {
    let run = |root, key: String| -> ProbeResult<bool> {
        Ok(registry::read_value(root, &key, name)?.is_some())
    };
    match location {
        StartupLocation::RunUser => run(HKEY_USERS, format!(r"{sid}\{RUN}")),
        StartupLocation::RunMachine => run(HKEY_LOCAL_MACHINE, RUN.to_owned()),
        StartupLocation::RunMachine32 => run(HKEY_LOCAL_MACHINE, RUN32.to_owned()),
        StartupLocation::FolderUser | StartupLocation::FolderCommon => {
            let folder = shell::known_folder(if location == StartupLocation::FolderUser {
                &FOLDERID_Startup
            } else {
                &FOLDERID_CommonStartup
            })?;
            Ok(Path::new(&folder).join(name).is_file())
        }
    }
}

/// Every startup app Windows lists for the interactive user, sorted by id,
/// with the reason All in never turns it off.
pub(crate) fn list(user: &InteractiveUser, wmi: Option<&Wmi>) -> ProbeResult<Vec<Listed>> {
    let exceptions = Exceptions::shared(wmi);
    let source = |location| {
        let (approved_root, approved_key) = approved_key(location, &user.sid);
        Source {
            location,
            approved_root,
            approved_key,
        }
    };

    let mut listed = run_entries(
        HKEY_USERS,
        &format!(r"{}\{RUN}", user.sid),
        &source(StartupLocation::RunUser),
        &exceptions,
    )?;
    listed.extend(run_entries(
        HKEY_LOCAL_MACHINE,
        RUN,
        &source(StartupLocation::RunMachine),
        &exceptions,
    )?);
    listed.extend(run_entries(
        HKEY_LOCAL_MACHINE,
        RUN32,
        &source(StartupLocation::RunMachine32),
        &exceptions,
    )?);
    let user_folder = shell::known_folder(&FOLDERID_Startup)?;
    listed.extend(folder_entries(
        &user_folder,
        &source(StartupLocation::FolderUser),
        &exceptions,
    ));
    let common_folder = shell::known_folder(&FOLDERID_CommonStartup)?;
    listed.extend(folder_entries(
        &common_folder,
        &source(StartupLocation::FolderCommon),
        &exceptions,
    ));
    listed.sort_by(|a, b| a.entry.id.cmp(&b.entry.id));
    Ok(listed)
}

/// Every startup entry the user may turn off, sorted by id.
pub(crate) fn read(user: &InteractiveUser, wmi: Option<&Wmi>) -> ProbeResult<Vec<OpRead>> {
    Ok(list(user, wmi)?
        .into_iter()
        .filter_map(|listed| {
            if let Some(why) = listed.kept {
                log::info!(
                    "scan: startup app {} ({}) is never offered: {}",
                    listed.entry.name,
                    listed.entry.publisher.as_deref().unwrap_or("unsigned"),
                    why.text()
                );
                return None;
            }
            Some(OpRead {
                target: Target::StartupEntry(listed.entry),
                current: OpValue::Bool(listed.enabled),
                default: None,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_found_in_a_run_command() {
        assert_eq!(
            program(r#""C:\Program Files\Steam\steam.exe" -silent"#).as_deref(),
            Some(r"C:\Program Files\Steam\steam.exe")
        );
        assert_eq!(
            program(r"C:\Program Files\App\app.exe --tray").as_deref(),
            Some(r"C:\Program Files\App\app.exe")
        );
        assert_eq!(program("rundll32 shell32.dll").as_deref(), Some("rundll32"));
        assert_eq!(program("  "), None);
    }

    #[test]
    fn a_lowercase_expansion_does_not_move_the_exe_end() {
        assert_eq!(program("İ.exe").as_deref(), Some("İ.exe"));
        assert_eq!(program("İ.EXE --tray").as_deref(), Some("İ.EXE"));
    }

    #[test]
    fn a_lowercase_contraction_does_not_move_the_exe_end() {
        assert_eq!(program("K.exe").as_deref(), Some("K.exe"));
        assert_eq!(
            program(r"C:\Tools\K.EXE -silent").as_deref(),
            Some(r"C:\Tools\K.EXE")
        );
    }

    #[test]
    fn an_odd_first_byte_means_disabled() {
        assert!(approved(None));
        assert!(approved(Some(&RegValue::Binary(vec![2, 0, 0]))));
        assert!(approved(Some(&RegValue::Binary(vec![6, 0, 0]))));
        assert!(!approved(Some(&RegValue::Binary(vec![3, 0, 0]))));
        assert!(!approved(Some(&RegValue::Binary(vec![7, 0, 0]))));
    }

    #[test]
    fn service_paths_resolve_windows_prefixes() {
        let windows = r"c:\windows\";
        assert_eq!(
            service_file(r"\SystemRoot\System32\drivers\x.sys", windows).as_deref(),
            Some(r"c:\windows\system32\drivers\x.sys")
        );
        assert_eq!(service_file(r"System32\drivers\x.sys", windows), None);
        assert_eq!(
            service_file(r"\??\C:\Program Files\Riot Vanguard\vgk.sys", windows).as_deref(),
            Some(r"C:\Program Files\Riot Vanguard\vgk.sys")
        );
        assert_eq!(
            service_file(r#""C:\Program Files\App\svc.exe" -k run"#, windows).as_deref(),
            Some(r"C:\Program Files\App\svc.exe")
        );
    }

    #[test]
    fn only_a_folder_of_one_product_counts() {
        assert_eq!(
            product_folder(r"C:\Program Files\Riot Vanguard\vgc.exe").as_deref(),
            Some(r"c:\program files\riot vanguard\")
        );
        assert_eq!(product_folder(r"C:\Program Files\svc.exe"), None);
        assert_eq!(product_folder(r"C:\svc.exe"), None);
    }

    #[test]
    fn what_cannot_be_recognised_or_belongs_to_a_service_is_kept() {
        let mut exceptions = Exceptions::empty();
        exceptions
            .service_publishers
            .push(company("Riot Games, Inc."));
        exceptions
            .service_dirs
            .push(r"c:\program files\x-vpn\".into());
        // Unsigned: never offered.
        assert!(exceptions.keeps(Some(r"C:\Tools\dock.exe"), None));
        // Same publisher as the anti-cheat service.
        assert!(exceptions.keeps(
            Some(r"C:\Riot Games\Riot Client\RiotClientServices.exe"),
            Some("Riot Games, Inc.")
        ));
        // In the folder of a VPN's service.
        assert!(exceptions.keeps(Some(r"C:\Program Files\X-VPN\tray.exe"), Some("X-VPN Ltd")));
        // An ordinary signed app is offered.
        assert!(!exceptions.keeps(
            Some(r"C:\Users\u\AppData\Local\Discord\Update.exe"),
            Some("Discord Inc.")
        ));
    }

    #[test]
    fn company_names_compare_without_legal_suffixes() {
        assert_eq!(company("NVIDIA Corporation"), company("NVIDIA"));
        assert_eq!(
            company("Realtek Semiconductor Corp."),
            "realtek semiconductor"
        );
        assert_eq!(company("Logitech Inc"), company("Logitech"));
        assert_eq!(
            company("Advanced Micro Devices, Inc."),
            "advanced micro devices"
        );
        assert_ne!(company("Valve Corp."), company("NVIDIA"));
    }
}
