//! Update commands (08 §7, 01 §6): status, check, install, and the notes
//! shown once after an update.

use tauri::AppHandle;

use super::{blocking, logged};
use crate::error::CommandError;
use crate::state::AppState;
use crate::update::{UpdateStatus, WhatsNew};

fn guarded<T>(
    state: &AppState,
    work: impl FnOnce() -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    let _task = state.begin()?;
    work()
}

/// The last known status, without a request. `dev`/`unchecked` until the
/// first background check answers.
#[tauri::command]
#[specta::specta]
pub fn update_status(app: AppHandle) -> UpdateStatus {
    crate::update::status(&app)
}

/// Checks GitHub now, and downloads a newer build at once (08 §7.2).
#[tauri::command]
#[specta::specta]
pub async fn update_check(app: AppHandle) -> Result<UpdateStatus, CommandError> {
    let result = blocking(app, |app, state| {
        guarded(state, || {
            crate::update::check_and_stage(app).map_err(CommandError::from)
        })
    })
    .await;
    logged("update_check", result)
}

/// `Restart to update`. Refused while a task runs or a run waits, so the
/// confirmation after a restart happens with the build that wrote (08 §7.2).
#[tauri::command]
#[specta::specta]
pub async fn update_install(app: AppHandle, build_id: u32) -> Result<(), CommandError> {
    let result = blocking(app, move |app, _| {
        crate::update::install(app, i64::from(build_id)).map_err(CommandError::from)
    })
    .await;
    logged("update_install", result)
}

/// The notes of the update that just finished, if not seen yet.
#[tauri::command]
#[specta::specta]
pub fn update_whats_new() -> Option<WhatsNew> {
    crate::update::whats_new()
}

/// Marks the notes as seen, so they do not show again at the next start.
#[tauri::command]
#[specta::specta]
pub fn update_whats_new_dismiss() -> Result<(), CommandError> {
    let result = crate::update::dismiss_whats_new().map_err(CommandError::from);
    logged("update_whats_new_dismiss", result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ossi_engine::catalog::Catalog;

    #[test]
    fn an_update_check_waits_while_another_task_runs() {
        let Ok(catalog) = Catalog::embedded() else {
            panic!("the embedded catalogue is valid");
        };
        let state = AppState::new(catalog, None);
        let running = state.begin_apply();
        assert!(running.is_ok());
        let mut ran = false;
        let blocked = guarded(&state, || {
            ran = true;
            Ok(())
        });
        assert!(matches!(blocked, Err(CommandError::TaskRunning)));
        assert!(!ran);
        drop(running);
        assert!(guarded(&state, || {
            ran = true;
            Ok(())
        })
        .is_ok());
        assert!(ran);
    }
}
