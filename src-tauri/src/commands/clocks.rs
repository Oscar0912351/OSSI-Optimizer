use ossi_engine::apply::ApplyError;
use ossi_engine::catalog::Catalog;
use ossi_engine::clocks::{self, WindowsClocks, WindowsCrashes, WindowsKeeper};
use ossi_engine::store::Store;
use tauri::AppHandle;

use super::{blocking, logged};
use crate::error::CommandError;

/// Starts the app without a window, to set the clocks and stop.
pub const CLOCKS_ARG: &str = "--clocks";

/// Creates or removes the task behind an overclock. A failure does not undo
/// the overclock: the app sets it again when it opens.
pub fn keep(store: &Store, catalog: &Catalog) {
    if let Err(error) = clocks::keep(store, catalog, &mut WindowsKeeper::new(CLOCKS_ARG)) {
        log::warn!("clocks: the sign-in task: {error}");
    }
}

/// Sets the overclock again after a restart, or turns it off after a crash.
/// The caller holds a COM scope.
pub fn restore(catalog: &Catalog) -> Result<(), ApplyError> {
    let Some(store) = Store::existing()? else {
        return Ok(());
    };
    let restored = clocks::restore(&store, catalog, &mut WindowsClocks, &mut WindowsCrashes)?;
    if restored != clocks::Restored::Nothing {
        log::info!("clocks: {restored:?}");
        keep(&store, catalog);
    }
    Ok(())
}

/// The tweaks a crash turned off since the user was last told, once.
#[tauri::command]
#[specta::specta]
pub async fn clocks_turned_off(app: AppHandle) -> Result<Vec<String>, CommandError> {
    let result = blocking(app, |_, _| match Store::existing()? {
        Some(store) => Ok(clocks::take_turned_off(&store)?),
        None => Ok(Vec::new()),
    })
    .await;
    logged("clocks_turned_off", result)
}
