use ossi_engine::autostart::{self, AutostartList, RecorderState};
use ossi_engine::store::Store;
use ossi_engine::ComScope;
use tauri::AppHandle;

use super::{blocking, logged};
use crate::error::CommandError;

/// Every app that starts at sign-in, with what Windows recorded it cost and
/// what it uses now (15). Reads only. A list read less than a minute ago is
/// reused, unless `force` asks for a fresh read.
#[tauri::command]
#[specta::specta]
pub async fn autostart_list(app: AppHandle, force: bool) -> Result<AutostartList, CommandError> {
    let result = blocking(app, move |_, state| {
        if let Some(list) = state.autostart(force) {
            log::info!("autostart: {} startup apps, reused", list.entries.len());
            return Ok(list);
        }
        let _com = ComScope::enter();
        let list = autostart::list()?;
        state.set_autostart(list.clone());
        log::info!("autostart: {} startup apps", list.entries.len());
        Ok(list)
    })
    .await;
    logged("autostart_list", result)
}

/// Turns one app on or off for the next sign-in and returns the state read
/// back (15 §6). Never while another task runs.
#[tauri::command]
#[specta::specta]
pub async fn autostart_set(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<bool, CommandError> {
    let result = blocking(app, move |_, state| {
        let _task = state.begin()?;
        let store = Store::system()?;
        let now = autostart::set_enabled(&store, &id, enabled)?;
        state.forget_autostart();
        Ok(now)
    })
    .await;
    logged("autostart_set", result)
}

/// Starts the Diagnostic Policy Service, which records the next sign-in
/// (15 §10 F2).
#[tauri::command]
#[specta::specta]
pub async fn autostart_start_recording(app: AppHandle) -> Result<RecorderState, CommandError> {
    let result = blocking(app, |_, _| Ok(autostart::start_recording()?)).await;
    logged("autostart_start_recording", result)
}
