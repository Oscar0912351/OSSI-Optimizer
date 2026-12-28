use ossi_engine::cleanup::{self, CleanupRecord, CleanupScan, CleanupScanProgress};
use ossi_engine::store::Store;
use ossi_engine::ComScope;
use tauri::{AppHandle, State};
use tauri_specta::Event;

use super::{blocking, logged};
use crate::error::CommandError;
use crate::events::{CleanupProgressEvent, CleanupScanProgressEvent};
use crate::state::{AppState, CleanupChoice};

fn scan_cached(
    state: &AppState,
    force: bool,
    progress: impl FnMut(CleanupScanProgress),
) -> Result<CleanupScan, CommandError> {
    let _task = state.begin()?;
    match state.cleanup(force) {
        CleanupChoice::Reuse(scan) => {
            log::info!("cleanup: {} categories reused", scan.items.len());
            Ok(scan)
        }
        CleanupChoice::Remeasure { scan, ids } => {
            let fresh = cleanup::remeasure(&scan, &ids)?;
            state.set_cleanup(fresh.clone());
            Ok(fresh)
        }
        CleanupChoice::Scan => {
            let scan = cleanup::scan(progress)?;
            state.set_cleanup(scan.clone());
            Ok(scan)
        }
    }
}

/// What Windows can clean up on the system drive, per category (16).
/// Reads only; can take a minute while Windows measures. Each category is
/// sent on `cleanup://scan-progress` as soon as it is measured. A scan read
/// recently is reused; after a cleanup only the categories that ran are
/// measured again. `force` reads the whole list again.
#[tauri::command]
#[specta::specta]
pub async fn cleanup_scan(app: AppHandle, force: bool) -> Result<CleanupScan, CommandError> {
    let result = blocking(app, move |app, state| {
        let _com = ComScope::enter();
        scan_cached(state, force, |progress| {
            if let Err(error) = CleanupScanProgressEvent(progress).emit(app) {
                log::warn!("cleanup: scan progress could not be sent: {error}");
            }
        })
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
        // Every category that ran may have changed; the rest of the cached
        // list is still what Windows reported.
        let ran: Vec<String> = record.items.iter().map(|item| item.id.clone()).collect();
        state.cleanup_ran(&ran);
        state.cleanup_freed(record.free_after);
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
        let record = cleanup::optimize(&store)?;
        state.cleanup_freed(record.free_after);
        Ok(record)
    })
    .await;
    logged("cleanup_optimize", result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ossi_engine::catalog::Catalog;

    const SCAN_JSON: &str = r#"{
        "drive": { "letter": "C:", "free_bytes": 10, "total_bytes": 20, "action": "retrim" },
        "items": [],
        "read_at": "2026-12-28T10:00:00Z"
    }"#;

    #[test]
    fn a_cleanup_scan_waits_while_another_task_runs() {
        let Ok(catalog) = Catalog::embedded() else {
            panic!("the embedded catalogue is valid");
        };
        let state = AppState::new(catalog, None);
        let Ok(scan) = serde_json::from_str::<CleanupScan>(SCAN_JSON) else {
            panic!("the sample scan is valid JSON");
        };
        state.set_cleanup(scan.clone());

        let running = state.begin_apply();
        assert!(running.is_ok());
        let blocked = scan_cached(&state, false, |_| {});
        assert!(matches!(blocked, Err(CommandError::TaskRunning)));
        drop(running);

        let reused = scan_cached(&state, false, |_| {});
        assert_eq!(reused.ok(), Some(scan));
    }
}
