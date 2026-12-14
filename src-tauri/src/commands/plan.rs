use ossi_engine::apply::{self, Warning};
use ossi_engine::catalog::TweakInfo;
use ossi_engine::planner::{self, Plans};
use ossi_engine::store::Store;
use tauri::{AppHandle, State};

use super::{blocking, logged};
use crate::error::CommandError;
use crate::state::AppState;

/// Both plans from the latest scan and the saved deselections (04).
#[tauri::command]
#[specta::specta]
pub async fn build_plans(app: AppHandle) -> Result<Plans, CommandError> {
    let result = blocking(app, |_, state| {
        let scan = state.scan().ok_or(CommandError::NoScan)?;
        // Building a plan reads; the folder is checked once per process here
        // instead of at every tick of a checkbox.
        let preferences = match Store::existing()? {
            Some(store) => store.preferences()?,
            None => Default::default(),
        };
        Ok(planner::build_plans(&scan, &state.catalog, &preferences))
    })
    .await;
    logged("build_plans", result)
}

/// Deselects a batch of tweaks (or startup apps as `<tweak>/<entry>`) for
/// future plans, or selects them again (B27, B33). Validated and written once
/// under the store lock; returns the updated sorted deselections.
#[tauri::command]
#[specta::specta]
pub async fn set_excluded(
    app: AppHandle,
    ids: Vec<String>,
    excluded: bool,
) -> Result<Vec<String>, CommandError> {
    let result = blocking(app, move |_, state| {
        let store = Store::system()?;
        let preferences = apply::set_excluded(&store, &state.catalog, &ids, excluded)?;
        state.set_before(None);
        Ok(preferences.excluded.into_iter().collect())
    })
    .await;
    logged("set_excluded", result)
}

/// What the UI shows about each tweak beside the plan: costs, evidence,
/// restart, what it requires and its sources (07 §5.4).
#[tauri::command]
#[specta::specta]
pub fn catalog_info(state: State<'_, AppState>) -> Vec<TweakInfo> {
    state.catalog.info()
}

/// Shown above the plans, from the latest scan (05 §3): Windows waits for a
/// restart of its own, or the PC is managed.
#[tauri::command]
#[specta::specta]
pub fn plan_warnings(state: State<'_, AppState>) -> Vec<Warning> {
    state
        .scan()
        .map(|scan| apply::warnings(&scan.profile))
        .unwrap_or_default()
}
