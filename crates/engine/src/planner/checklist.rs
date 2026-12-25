//! Findings for the manual checklist (02 §5): things the scan can see but
//! the app does not change itself. A finding is shown only when it is sure.
//! Refresh rate is omitted from the plan checklist when `display.refresh-rate.max`
//! is already in a plan or already set.
//! An old GPU driver and little free space have no safe rule or threshold
//! yet and are not reported (see DECISIONS, fase 3). Resizable BAR has no
//! vendor-neutral read yet (research, 2026-12-23).

use serde::{Deserialize, Serialize};

use crate::profile::{Chassis, FormFactor, GpuKind, Media, MemoryModule, Probe, SystemProfile};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "finding", rename_all = "snake_case")]
pub enum Finding {
    /// The display runs below its highest refresh rate at this resolution.
    RefreshBelowMax {
        /// Index into `displays`.
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        display: usize,
        name: Option<String>,
        current_hz: u32,
        max_hz: u32,
    },
    /// The display is connected to the integrated GPU although the machine
    /// has a discrete one.
    DisplayOnIntegratedGpu {
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        display: usize,
        name: Option<String>,
    },
    SystemDiskIsHdd,
    /// Only one memory module. Only on desktops; on laptops with soldered
    /// memory the count is not sure (02 §5).
    SingleMemoryModule,
    /// Firmware reports a lower running speed than the module's own rating.
    /// XMP or EXPO is set in the BIOS; the app cannot change it.
    MemoryBelowRated {
        configured_mts: u32,
        rated_mts: u32,
    },
    /// Dynamic refresh rate is on. Microsoft documents that it can cap
    /// games that are not made for VRR below the display's highest rate.
    DynamicRefreshRateOn {
        #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
        display: usize,
        name: Option<String>,
    },
}

pub fn findings(profile: &SystemProfile) -> Vec<Finding> {
    let mut found = Vec::new();
    let gpus = profile.gpus.known().map(Vec::as_slice).unwrap_or_default();
    let has_discrete = gpus
        .iter()
        .any(|g| g.kind == Probe::Known(GpuKind::Discrete));
    for (index, display) in profile
        .displays
        .known()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let name = display.name.known().cloned();
        if let (Probe::Known(mode), Probe::Known(max)) = (&display.mode, &display.max_refresh_hz) {
            if mode.refresh_hz < *max {
                found.push(Finding::RefreshBelowMax {
                    display: index,
                    name: name.clone(),
                    current_hz: mode.refresh_hz,
                    max_hz: *max,
                });
            }
        }
        let on_integrated = display
            .gpu
            .and_then(|i| gpus.get(i))
            .is_some_and(|g| g.kind == Probe::Known(GpuKind::Integrated));
        if on_integrated && has_discrete {
            found.push(Finding::DisplayOnIntegratedGpu {
                display: index,
                name: name.clone(),
            });
        }
        if display.dynamic_refresh_rate == Probe::Known(true) {
            found.push(Finding::DynamicRefreshRateOn {
                display: index,
                name,
            });
        }
    }
    let disks = profile
        .storage
        .disks
        .known()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if disks
        .iter()
        .any(|d| d.is_system == Probe::Known(true) && d.media == Probe::Known(Media::Hdd))
    {
        found.push(Finding::SystemDiskIsHdd);
    }
    if profile.chassis == Probe::Known(Chassis::Desktop)
        && profile.memory.modules.known().is_some_and(|m| m.len() == 1)
    {
        found.push(Finding::SingleMemoryModule);
    }
    if let Some((configured_mts, rated_mts)) = memory_below_rated(
        profile
            .memory
            .modules
            .known()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    ) {
        found.push(Finding::MemoryBelowRated {
            configured_mts,
            rated_mts,
        });
    }
    found
}

/// The running speed and the rated speed, when every module can be read,
/// none is soldered, and at least one runs more than 5 % below its rating.
fn memory_below_rated(modules: &[MemoryModule]) -> Option<(u32, u32)> {
    if modules.is_empty() {
        return None;
    }
    let mut configured = u32::MAX;
    let mut rated = 0;
    let mut below = false;
    for module in modules {
        match module.form_factor {
            Probe::Known(FormFactor::Chip) => return None,
            Probe::Known(_) => {}
            Probe::Unknown(_) => return None,
        }
        let (Probe::Known(rated_mts), Probe::Known(configured_mts)) =
            (&module.speed_mts, &module.configured_speed_mts)
        else {
            return None;
        };
        configured = configured.min(*configured_mts);
        rated = rated.max(*rated_mts);
        if configured_mts.saturating_mul(100) < rated_mts.saturating_mul(95) {
            below = true;
        }
    }
    below.then_some((configured, rated))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use crate::profile::{MemoryKind, MemoryModule, Probe};

    fn module(rated: u32, configured: u32, form: FormFactor) -> MemoryModule {
        MemoryModule {
            size_bytes: 16 << 30,
            kind: Probe::Known(MemoryKind::Ddr5),
            form_factor: Probe::Known(form),
            speed_mts: Probe::Known(rated),
            configured_speed_mts: Probe::Known(configured),
        }
    }

    #[test]
    fn memory_below_rated_needs_every_module_and_a_clear_gap() {
        assert_eq!(
            memory_below_rated(&[module(6000, 4800, FormFactor::Dimm)]),
            Some((4800, 6000))
        );
        assert_eq!(
            memory_below_rated(&[module(5600, 5600, FormFactor::Dimm)]),
            None
        );
        assert_eq!(
            memory_below_rated(&[module(5600, 5400, FormFactor::Dimm)]),
            None,
            "under 5 % is noise, not a finding"
        );
        assert_eq!(
            memory_below_rated(&[module(7467, 5600, FormFactor::Chip)]),
            None,
            "soldered memory has no XMP switch"
        );
    }
}
