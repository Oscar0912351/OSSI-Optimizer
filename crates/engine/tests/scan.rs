//! Scans this machine. Reads only; nothing is written (09 §1).

#![allow(clippy::unwrap_used, reason = "test helper")]

use ossi_engine::catalog::Catalog;
use ossi_engine::profile::{Probe, ScanError, ScanProgress, ScanStep, UnknownReason, Unsupported};
use ossi_engine::scan::{scan, ScanResult};
use ossi_engine::state::TweakState;

/// Run a scan, or skip when the host is Windows Server (GitHub's windows-latest).
/// The product only supports Windows 11 workstation, so the scan rejects Server
/// before any data is read; there is nothing for these tests to assert there.
fn run(
    on_progress: impl FnMut(ScanProgress),
) -> Option<ScanResult> {
    match scan(&Catalog::embedded().unwrap(), on_progress) {
        Ok(result) => Some(result),
        Err(ScanError::Unsupported { reasons }) if reasons == [Unsupported::Server] => {
            eprintln!("skipped: host is Windows Server, not a Windows 11 workstation");
            None
        }
        Err(error) => panic!("scan failed: {error}"),
    }
}

#[test]
fn scan_reports_every_step_and_keeps_its_budget() {
    let mut steps = Vec::new();
    let Some(result) = run(|progress| steps.push(progress.step)) else {
        return;
    };
    let profile = &result.profile;
    assert_eq!(steps, ScanStep::ALL);
    // 02 §8: at most 5 seconds, tweak state included.
    assert!(
        result.duration_ms < 5_000,
        "scan took {} ms",
        result.duration_ms
    );
    assert_eq!(
        result.states.len(),
        Catalog::embedded().unwrap().tweaks.len()
    );
    assert!(profile.cpu.physical_cores.is_known());
    assert!(profile.memory.total_bytes.is_known());
}

#[test]
fn scan_contains_no_names_of_this_machine_or_user() {
    let Some(result) = run(|_| {}) else {
        return;
    };
    let json = serde_json::to_string(&result).unwrap().to_lowercase();
    for variable in ["COMPUTERNAME", "USERNAME"] {
        let Ok(value) = std::env::var(variable) else {
            continue;
        };
        assert!(
            !json.contains(&value.to_lowercase()),
            "the profile contains {variable}"
        );
    }
}

#[test]
fn sources_that_need_elevation_say_so() {
    let Some(result) = run(|_| {}) else {
        return;
    };
    let profile = &result.profile;
    if profile.environment.elevated {
        return;
    }
    assert!(matches!(
        profile.security.system_drive_encryption,
        Probe::Unknown(UnknownReason::NeedsElevation)
    ));
    assert!(matches!(
        profile.security.secure_boot,
        Probe::Unknown(UnknownReason::NeedsElevation)
    ));
    let bitlocker = result
        .states
        .iter()
        .find(|s| s.tweak == "security.bitlocker.off")
        .unwrap();
    assert_eq!(
        bitlocker.state,
        TweakState::Unknown(UnknownReason::NeedsElevation)
    );
}
