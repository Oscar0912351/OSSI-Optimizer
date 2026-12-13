//! Tweak state (02 §4): how each tweak in the catalogue stands on this
//! machine right now. Computed only by the engine; reads only.

use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, Context, OpValue, Target, Truth, Tweak};
use crate::ops::OpReader;
use crate::profile::{SystemProfile, UnknownReason};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum TweakState {
    /// Every operation already stands as wanted.
    Applied,
    /// None does.
    NotApplied,
    /// Some do.
    Partial,
    /// `applies_when` is not met, or there is nothing to change on this
    /// machine (for example no startup apps).
    NotApplicable,
    /// An operation could not be read, or the condition rests on an
    /// unknown field.
    Unknown(UnknownReason),
}

/// One expanded operation: where, what is there, what is wanted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct OpStatus {
    pub target: Target,
    pub current: OpValue,
    pub desired: OpValue,
    pub matches: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct TweakStatus {
    pub tweak: String,
    pub state: TweakState,
    /// Empty unless the operations were read.
    pub ops: Vec<OpStatus>,
}

/// The state of one tweak. Operations are only read when the condition is
/// met.
pub fn evaluate(context: &Context, tweak: &Tweak, reader: &mut impl OpReader) -> TweakStatus {
    let status = |state, ops| TweakStatus {
        tweak: tweak.id.clone(),
        state,
        ops,
    };
    match tweak
        .applies_when
        .as_ref()
        .map_or(Truth::True, |c| c.eval(context))
    {
        Truth::False => return status(TweakState::NotApplicable, Vec::new()),
        Truth::Unknown(reason) => {
            log::info!(
                "scan: {} is unknown: its condition rests on an unknown field: {reason}",
                tweak.id
            );
            return status(TweakState::Unknown(reason), Vec::new());
        }
        Truth::True => {}
    }
    let mut ops = Vec::new();
    for op in &tweak.ops {
        match reader.read(op) {
            // A value the user chose themselves is not offered (`from`).
            Ok(reads) => ops.extend(reads.into_iter().filter(|read| op.offered(read)).map(
                |read| OpStatus {
                    matches: op.matches(&read),
                    desired: op.desired(),
                    target: read.target,
                    current: read.current,
                },
            )),
            Err(reason) => {
                match &reason {
                    UnknownReason::Failed(message) => {
                        log::warn!("scan: {} could not be read: {message}", tweak.id);
                    }
                    other => log::info!("scan: {} could not be read: {other}", tweak.id),
                }
                return status(TweakState::Unknown(reason), Vec::new());
            }
        }
    }
    let matching = ops.iter().filter(|op| op.matches).count();
    let state = if ops.is_empty() {
        TweakState::NotApplicable
    } else if matching == ops.len() {
        TweakState::Applied
    } else if matching == 0 {
        TweakState::NotApplied
    } else {
        TweakState::Partial
    };
    status(state, ops)
}

/// The state of every tweak that can be planned, in catalogue order.
pub fn tweak_states(
    profile: &SystemProfile,
    catalog: &Catalog,
    reader: &mut impl OpReader,
) -> Vec<TweakStatus> {
    let context = Context::new(profile);
    catalog
        .plannable()
        .map(|tweak| evaluate(&context, tweak, reader))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;
    use crate::catalog::ops::{OpRead, Operation};
    use crate::profile::ProbeResult;

    /// One registry value per name; an operation of another type has no
    /// place on this machine (a task or service Windows does not have).
    struct Reader(Vec<(&'static str, OpValue)>);

    impl OpReader for Reader {
        fn read(&mut self, op: &Operation) -> ProbeResult<Vec<OpRead>> {
            let Operation::RegistryValue {
                hive, key, name, ..
            } = op
            else {
                return Ok(Vec::new());
            };
            let current = self
                .0
                .iter()
                .find(|(n, _)| n == name)
                .map_or(OpValue::Absent, |(_, v)| v.clone());
            Ok(vec![OpRead {
                target: Target::Registry {
                    hive: *hive,
                    key: key.clone(),
                    name: name.clone(),
                },
                current,
                default: None,
            }])
        }
    }

    fn state_of(id: &str, values: Vec<(&'static str, OpValue)>) -> TweakStatus {
        let catalog = Catalog::embedded().unwrap();
        let text = include_str!("../tests/profiles/amd_desktop.json");
        let profile: SystemProfile = serde_json::from_str(text).unwrap();
        let context = Context::new(&profile);
        evaluate(&context, catalog.get(id).unwrap(), &mut Reader(values))
    }

    #[test]
    fn a_value_the_user_chose_is_not_offered() {
        let text = |v: &str| OpValue::String(v.into());
        // Windows' default menu delay is offered.
        let default = state_of(
            "comfort.menu-delay.short",
            vec![("MenuShowDelay", text("400"))],
        );
        assert_eq!(default.state, TweakState::NotApplied);
        assert_eq!(default.ops.len(), 1);
        // The user's own 20 ms is left alone: nothing to change here.
        let own = state_of(
            "comfort.menu-delay.short",
            vec![("MenuShowDelay", text("20"))],
        );
        assert_eq!(own.state, TweakState::NotApplicable);
        assert!(own.ops.is_empty());
        // Once written it reads as applied, so undo and drift still work.
        let done = state_of(
            "comfort.menu-delay.short",
            vec![("MenuShowDelay", text("100"))],
        );
        assert_eq!(done.state, TweakState::Applied);
    }

    #[test]
    fn a_place_windows_does_not_have_is_not_applicable_not_unknown() {
        // The service and the tasks give no place in this reader.
        for id in [
            "background.search-indexing.off",
            "privacy.telemetry-tasks.off",
        ] {
            let status = state_of(id, Vec::new());
            assert_eq!(status.state, TweakState::NotApplicable, "{id}");
        }
    }
}
