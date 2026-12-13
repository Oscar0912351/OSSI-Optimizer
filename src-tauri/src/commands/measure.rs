use ossi_engine::measure::{self, MeasureStatus, Measurement, Phase};
use tauri::{AppHandle, State};
use tauri_specta::Event;

use super::{blocking, logged};
use crate::error::CommandError;
use crate::events::MeasureProgressEvent;
use crate::state::{AppState, BeforeBaseline};

/// Measures for 30 seconds (06 §4.1) with progress once a second on
/// `measure://progress`. A valid before measurement is kept bound to the
/// active scan and approved plan revision until applied. `cancel_measure`
/// stops it.
#[tauri::command]
#[specta::specta]
pub async fn measure(
    app: AppHandle,
    phase: Phase,
    revision: Option<String>,
) -> Result<Measurement, CommandError> {
    let result = blocking(app, move |app, state| {
        let _task = state.begin()?;
        let _measuring = state.measuring();
        let scan_id = if phase == Phase::Before {
            state.set_before(None);
            Some(state.scan().ok_or(CommandError::NoScan)?.scan_id)
        } else {
            None
        };
        let cancel = state.measure_cancel();
        let measurement = measure::measure(phase, None, &cancel, |progress| {
            if let Err(error) = MeasureProgressEvent(progress).emit(app) {
                log::warn!("measure: progress could not be sent: {error}");
            }
        })
        .map_err(|error| CommandError::Measure { error })?;
        if let (Phase::Before, Some(scan_id), Some(revision)) = (phase, scan_id, revision) {
            let same_scan = state
                .scan()
                .is_some_and(|current| current.scan_id == scan_id);
            if same_scan && measurement.status == MeasureStatus::Ok {
                state.set_before(Some(BeforeBaseline {
                    scan_id,
                    revision,
                    measurement: measurement.clone(),
                }));
            }
        }
        Ok(measurement)
    })
    .await;
    logged("measure", result)
}

#[tauri::command]
#[specta::specta]
pub fn cancel_measure(state: State<'_, AppState>) {
    state.cancel_measure();
}
