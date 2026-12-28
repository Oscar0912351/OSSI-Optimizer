use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, IServiceProvider,
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser,
    ShellWindows, CSIDL_DESKTOP, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use serde::Deserialize;
use specta::Type;
use tauri::State;

use super::logged;
use crate::error::CommandError;
use crate::state::AppState;

/// What the app may open outside itself. The UI names a place; it never
/// sends an address (01 §1).
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum External {
    /// Virus & threat protection settings, for Tamper Protection (B28).
    WindowsSecurity,
    /// One of a tweak's sources in the catalogue.
    Source {
        tweak: String,
        index: u32,
    },
    /// The signed-in user's account at OSSI Central.
    Account,
    /// Central's page for a forgotten password (B55).
    ForgotPassword,
    Terms,
    Privacy,
    /// The app's public repository.
    Repository,
    /// Windows' System Restore wizard (17 §1). The app never restores itself.
    SystemRestore,
    /// System Properties > System Protection (17 §1, §5).
    SystemProtection,
}

/// Opens a page in the user's browser or a Windows settings page. Goes
/// through the desktop shell, so the page opens as the user and not with
/// the app's administrator rights (08 §3.2).
#[tauri::command]
#[specta::specta]
pub fn open_external(state: State<'_, AppState>, target: External) -> Result<(), CommandError> {
    if let Some(program) = windows_tool(&target) {
        return logged("open_external", launch(program));
    }
    let address = match &target {
        External::WindowsSecurity => Some("windowsdefender://threatsettings".to_owned()),
        External::Source { tweak, index } => state
            .catalog
            .get(tweak)
            .and_then(|t| t.sources.get(*index as usize))
            .filter(|url| url.starts_with("https://"))
            .cloned(),
        External::Account => Some("https://ossidev.dk/dashboard".to_owned()),
        External::ForgotPassword => Some("https://ossidev.dk/forgot-password".to_owned()),
        External::Terms => Some("https://ossidev.dk/legal/terms".to_owned()),
        External::Privacy => Some("https://ossidev.dk/legal/privacy".to_owned()),
        External::Repository => Some(env!("CARGO_PKG_REPOSITORY").to_owned()),
        External::SystemRestore | External::SystemProtection => None,
    };
    let result = match address {
        Some(address) => open(&address),
        None => Err(CommandError::Internal {
            message: format!("there is nothing to open for {target:?}"),
        }),
    };
    logged("open_external", result)
}

/// Windows' own tools that need administrator rights. They start from the
/// app, which already runs elevated, so Windows asks no second time.
fn windows_tool(target: &External) -> Option<&'static str> {
    match target {
        External::SystemRestore => Some("rstrui.exe"),
        External::SystemProtection => Some("SystemPropertiesProtection.exe"),
        _ => None,
    }
}

fn launch(program: &str) -> Result<(), CommandError> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let path = std::path::Path::new(&root).join("System32").join(program);
    std::process::Command::new(&path)
        .spawn()
        .map(|_| ())
        .map_err(|error| CommandError::Internal {
            message: format!("{} could not be started: {error}", path.display()),
        })
}

/// How long the desktop shell may take to accept a page before the command
/// returns a calm error instead of hanging the caller.
const OPEN_LIMIT: Duration = Duration::from_secs(5);

fn open_with(
    address: &str,
    limit: Duration,
    run: impl FnOnce() -> windows::core::Result<()> + Send + 'static,
) -> Result<(), CommandError> {
    let (send, receive) = mpsc::channel();
    // A thread of its own, so COM runs in a fresh apartment.
    std::thread::spawn(move || {
        let _ = send.send(run());
    });
    match receive.recv_timeout(limit) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(CommandError::Internal {
            message: format!("the desktop shell could not open {address}: {error}"),
        }),
        Err(RecvTimeoutError::Timeout) => {
            log::warn!(
                "open: the desktop shell did not answer within {} ms while opening {address}",
                limit.as_millis()
            );
            Err(CommandError::Internal {
                message: format!("the desktop shell did not respond while opening {address}"),
            })
        }
        Err(RecvTimeoutError::Disconnected) => {
            let error = windows::core::Error::from(E_FAIL);
            Err(CommandError::Internal {
                message: format!("the desktop shell could not open {address}: {error}"),
            })
        }
    }
}

/// Also used for the sign-in page (08 §3.2). Asks the desktop's own shell to
/// open the address, so the browser starts as the user and not with the
/// app's administrator rights. Explorer's command line can't do this: it
/// opens Documents for any address with a query (`?`).
pub(crate) fn open(address: &str) -> Result<(), CommandError> {
    let owned = address.to_owned();
    open_with(address, OPEN_LIMIT, move || shell_execute(&owned))
}

/// Raymond Chen's route to the shell that runs the desktop: Shell windows →
/// desktop → its folder view → `IShellDispatch2::ShellExecute`.
fn shell_execute(address: &str) -> windows::core::Result<()> {
    // SAFETY: balanced by CoUninitialize below when this call succeeded.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    // SAFETY: plain COM calls on interfaces this function owns.
    let result = unsafe {
        (|| {
            let windows: IShellWindows =
                CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let mut hwnd = 0;
            let desktop = windows.FindWindowSW(
                &VARIANT::from(CSIDL_DESKTOP as i32),
                &VARIANT::default(),
                SWC_DESKTOP,
                &mut hwnd,
                SWFO_NEEDDISPATCH,
            )?;
            let browser: IShellBrowser = desktop
                .cast::<IServiceProvider>()?
                .QueryService(&SID_STopLevelBrowser)?;
            let view: IShellFolderViewDual = browser
                .QueryActiveShellView()?
                .GetItemObject::<IDispatch>(SVGIO_BACKGROUND)?
                .cast()?;
            let shell: IShellDispatch2 = view.Application()?.cast()?;
            // The app was clicked, so it may hand the foreground on: the
            // browser then comes to the front instead of opening behind.
            if let Err(error) = AllowSetForegroundWindow(ASFW_ANY) {
                log::debug!("open: the foreground could not be handed on: {error}");
            }
            let none = VARIANT::default();
            shell.ShellExecute(&BSTR::from(address), &none, &none, &none, &none)
        })()
    };
    // SAFETY: matches the successful CoInitializeEx above.
    unsafe { CoUninitialize() };
    result
}

#[cfg(test)]
mod tests {
    use super::{open, open_with};
    use crate::error::CommandError;
    use std::time::{Duration, Instant};

    /// Opens the sign-in page in the real browser; run by hand with
    /// `--ignored` and check that the browser, not Explorer, shows it.
    #[test]
    #[ignore = "opens the browser"]
    fn opens_an_address_with_a_query() {
        let result = open("https://ossidev.dk/authorize?client_id=ossi-optimizer");
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn a_hung_shell_returns_a_calm_error_instead_of_blocking() {
        let started = Instant::now();
        let result = open_with("https://ossidev.dk", Duration::from_millis(40), || {
            std::thread::sleep(Duration::from_millis(250));
            Ok(())
        });
        let elapsed = started.elapsed();
        let message = match result {
            Err(CommandError::Internal { message }) => message,
            other => panic!("expected an internal error, got {other:?}"),
        };
        assert!(message.contains("did not respond"), "{message}");
        assert!(elapsed < Duration::from_millis(200), "waited {elapsed:?}");
    }
}
