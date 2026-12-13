use ossi_engine::autostart::{self, AutostartList, RecorderState};
use ossi_engine::store::Store;
use ossi_engine::ComScope;
use tauri::AppHandle;

use super::{blocking, logged};
use crate::error::CommandError;

/// Every app that starts at sign-in, with what Windows recorded it cost and
/// what it uses now (15). Reads only.
#[tauri::command]
#[specta::specta]
pub async fn autostart_list(app: AppHandle) -> Result<AutostartList, CommandError> {
    let result = blocking(app, |_, _| {
        let _com = ComScope::enter();
        let list = autostart::list()?;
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
        Ok(autostart::set_enabled(&store, &id, enabled)?)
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
