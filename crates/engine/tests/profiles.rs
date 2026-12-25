//! The fixed profiles used by the planner tests (09 fase 1). Each must match
//! the current `SystemProfile` shape exactly.

#![allow(clippy::unwrap_used, reason = "test helper")]

use std::path::PathBuf;

use ossi_engine::profile::{support, SystemProfile, Unsupported, SCHEMA};

const PROFILES: [&str; 6] = [
    "amd_desktop",
    "amd_x3d_dual_ccd",
    "intel_hybrid",
    "laptop",
    "virtual_machine",
    "too_old_build",
];

fn load(name: &str) -> (SystemProfile, serde_json::Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/profiles")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let profile: SystemProfile =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    (profile, value)
}

#[test]
fn every_profile_round_trips_without_losing_fields() {
    for name in PROFILES {
        let (profile, value) = load(name);
        assert_eq!(profile.schema, SCHEMA, "{name}");
        assert_eq!(
            serde_json::to_value(&profile).unwrap(),
            value,
            "{name} does not match the profile shape"
        );
    }
}

#[test]
fn only_the_old_build_is_unsupported() {
    for name in PROFILES {
        let (profile, _) = load(name);
        let result = support::check(&profile.os);
        if name == "too_old_build" {
            assert_eq!(
                result,
                Err(vec![Unsupported::BuildTooOld {
                    build: 22631,
                    minimum: support::MIN_BUILD
                }])
            );
        } else {
            assert_eq!(result, Ok(()), "{name}");
        }
    }
}
