use ossi_engine::cleanup::{self, CleanupRecord, CleanupScan};
use ossi_engine::store::Store;
use ossi_engine::ComScope;
use tauri::{AppHandle, State};
use tauri_specta::Event;

use super::{blocking, logged};
use crate::error::CommandError;
use crate::events::{CleanupProgressEvent, CleanupScanProgressEvent};
use crate::state::AppState;

/// What Windows can clean up on the system drive, per category (16).
/// Reads only; can take a minute while Windows measures. Each category is
/// sent on `cleanup://scan-progress` as soon as it is measured.
#[tauri::command]
#[specta::specta]
pub async fn cleanup_scan(app: AppHandle) -> Result<CleanupScan, CommandError> {
    let result = blocking(app, |app, _| {
        let _com = ComScope::enter();
        Ok(cleanup::scan(|progress| {
            if let Err(error) = CleanupScanProgressEvent(progress).emit(app) {
                log::warn!("cleanup: scan progress could not be sent: {error}");
            }
        })?)
    })
    .await;
    logged("cleanup_scan", result)
}

/// Cleans the chosen categories; progress on `cleanup://progress`.
/// `cancel_cleanup` stops after the handler that runs. Never while another
/// task runs.
#[tauri::command]
#[specta::specta]
pub async fn cleanup_run(app: AppHandle, ids: Vec<String>) -> Result<CleanupRecord, CommandError> {
    let result = blocking(app, move |app, state| {
        let _task = state.begin()?;
        let _com = ComScope::enter();
        let store = Store::system()?;
        let cancel = state.cleanup_cancel();
        let record = cleanup::run(&store, &ids, &cancel, |progress| {
            if let Err(error) = CleanupProgressEvent(progress).emit(app) {
                log::warn!("cleanup: progress could not be sent: {error}");
            }
        })?;
        Ok(record)
    })
    .await;
    logged("cleanup_run", result)
}

#[tauri::command]
#[specta::specta]
pub fn cancel_cleanup(state: State<'_, AppState>) {
    log::info!("cleanup: cancel asked for");
    state.cancel_cleanup();
}

/// Optimizes the system drive with Windows' `defrag /O` (16 §13).
#[tauri::command]
#[specta::specta]
pub async fn cleanup_optimize(app: AppHandle) -> Result<CleanupRecord, CommandError> {
    let result = blocking(app, |_, state| {
        let _task = state.begin()?;
        let _com = ComScope::enter();
        let store = Store::system()?;
        Ok(cleanup::optimize(&store)?)
    })
    .await;
    logged("cleanup_optimize", result)
}
