use ossi_engine::measure::Cancel;
use ossi_engine::restore_points::{self, CreatedPoint, RestorePointList};
use ossi_engine::store::Store;
use ossi_engine::ComScope;
use tauri::AppHandle;

use super::{blocking, logged};
use crate::error::CommandError;

/// Windows' restore points on the system drive, System Protection and the
/// space they use (17). Reads only.
#[tauri::command]
#[specta::specta]
pub async fn restore_points_list(app: AppHandle) -> Result<RestorePointList, CommandError> {
    let result = blocking(app, |_, _| {
        let _com = ComScope::enter();
        let store = Store::existing()?;
        let list = restore_points::list(store.as_ref())?;
        log::info!("restore points: {} listed", list.points.len());
        Ok(list)
    })
    .await;
    logged("restore_points_list", result)
}

/// Creates a restore point with the user's name and returns what Windows
/// did with the list read back (17 §3). Never while another task runs.
#[tauri::command]
#[specta::specta]
pub async fn restore_point_create(
    app: AppHandle,
    name: String,
) -> Result<CreatedPoint, CommandError> {
    let result = blocking(app, move |_, state| {
        let _task = state.begin()?;
        let _com = ComScope::enter();
        let store = Store::system()?;
        Ok(restore_points::create(&store, &name, &Cancel::new())?)
    })
    .await;
    logged("restore_point_create", result)
}

/// Deletes any restore point and returns the list read back (17 §4).
#[tauri::command]
#[specta::specta]
pub async fn restore_point_delete(
    app: AppHandle,
    sequence: u32,
) -> Result<RestorePointList, CommandError> {
    let result = blocking(app, move |_, state| {
        let _task = state.begin()?;
        let _com = ComScope::enter();
        let store = Store::system()?;
        Ok(restore_points::delete(&store, sequence, &Cancel::new())?)
    })
    .await;
    logged("restore_point_delete", result)
}
