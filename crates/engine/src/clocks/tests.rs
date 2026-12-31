#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeMap;

use time::Duration;

use super::*;
use crate::apply::tests::{temp_store, TempStore};
use crate::planner::PlanKind;
use crate::profile::{Probe, UnknownReason};
use crate::reboot::Refusal;
use crate::run::{Run, UndoStatus};

const MILD: &str = "gaming.gpu-overclock.mild";

struct Card {
    offsets: BTreeMap<String, i32>,
    sets: usize,
}

impl Clocks for Card {
    fn get(&mut self, target: &Target) -> Result<Option<i32>, String> {
        Ok(Some(
            self.offsets.get(&target.place_key()).copied().unwrap_or(0),
        ))
    }

    fn set(&mut self, target: &Target, mhz: i32) -> Result<(), String> {
        self.sets += 1;
        self.offsets.insert(target.place_key(), mhz);
        Ok(())
    }
}

struct Log(ProbeResult<Option<OffsetDateTime>>);

impl Crashes for Log {
    fn since(&mut self, at: OffsetDateTime) -> ProbeResult<bool> {
        self.0.clone().map(|crash| crash.is_some_and(|c| c > at))
    }
}

#[derive(Default)]
struct Task(bool);

impl Keeper for Task {
    fn keep(&mut self) -> Result<(), Refusal> {
        self.0 = true;
        Ok(())
    }

    fn remove(&mut self) -> Result<bool, String> {
        Ok(std::mem::take(&mut self.0))
    }
}

fn target(domain: &str) -> serde_json::Value {
    serde_json::json!({
        "type": "gpu_clock", "uuid": "GPU-1", "domain": domain,
        "name": Probe::Known("NVIDIA GeForce RTX 4070".to_owned()),
    })
}

/// A finished run that applied Mild, and the card after a restart.
fn after_restart() -> (TempStore, Catalog, Card, OffsetDateTime) {
    let temp = temp_store();
    let catalog = Catalog::embedded().unwrap();
    let taken = OffsetDateTime::now_utc() - Duration::hours(1);
    let at = taken
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let op = |index: usize, domain: &str, mhz: i32| {
        serde_json::json!({
            "op": index, "kind": "gpu_clock", "target": target(domain),
            "before": { "kind": "megahertz", "value": 0 },
            "written": { "kind": "megahertz", "value": mhz }, "created": [],
        })
    };
    let run = Run {
        id: "0000000000000001".into(),
        schema: 1,
        plan: PlanKind::Extreme,
        scan_id: "test".into(),
        catalog_version: catalog.version,
        started_at: taken,
        finished_at: Some(taken),
        state: RunState::Completed,
        restore_point: None,
        items: serde_json::from_value(serde_json::json!([{
            "tweak": MILD, "status": "applied", "phase": 1, "error": null,
            "snapshot": { "taken_at": at, "ops": [op(0, "core", 100), op(1, "memory", 1000)] },
        }]))
        .unwrap(),
        measurements: Default::default(),
        undo: Vec::new(),
        confirmed_at: None,
        reopen: None,
    };
    temp.store.save_run(&run).unwrap();
    let card = Card {
        offsets: BTreeMap::new(),
        sets: 0,
    };
    (temp, catalog, card, taken)
}

fn offsets(card: &Card) -> Vec<i32> {
    card.offsets.values().copied().collect()
}

#[test]
fn a_restart_sets_the_owned_offsets_again_and_only_once() {
    let (temp, catalog, mut card, _) = after_restart();
    let mut log = Log(Ok(None));
    let first = restore(&temp.store, &catalog, &mut card, &mut log).unwrap();
    assert_eq!(first, Restored::Standing { set: 2 });
    assert_eq!(offsets(&card), [100, 1000]);
    let second = restore(&temp.store, &catalog, &mut card, &mut log).unwrap();
    assert_eq!(second, Restored::Standing { set: 0 });
    assert_eq!(card.sets, 2);
}

#[test]
fn a_crash_turns_the_overclock_off_and_it_stays_off() {
    let (temp, catalog, mut card, taken) = after_restart();
    restore(&temp.store, &catalog, &mut card, &mut Log(Ok(None))).unwrap();
    // A crash from before the offsets were last set was not theirs.
    let mut old = Log(Ok(Some(taken + Duration::minutes(5))));
    let kept = restore(&temp.store, &catalog, &mut card, &mut old).unwrap();
    assert_eq!(kept, Restored::Standing { set: 0 });

    let mut log = Log(Ok(Some(OffsetDateTime::now_utc() + Duration::seconds(1))));
    let off = restore(&temp.store, &catalog, &mut card, &mut log).unwrap();
    let tweaks = vec![MILD.to_owned()];
    assert_eq!(
        off,
        Restored::TurnedOff {
            tweaks: tweaks.clone()
        }
    );
    assert_eq!(offsets(&card), [0, 0]);
    assert!(temp.store.preferences().unwrap().excluded.contains(MILD));
    let run = temp.store.run("0000000000000001").unwrap().unwrap();
    assert_eq!(run.undo[0].status, UndoStatus::Restored);
    assert!(run.undo[0].after_crash);
    // The next sign-in has nothing to set, and the user is told once.
    let next = restore(&temp.store, &catalog, &mut card, &mut Log(Ok(None))).unwrap();
    assert_eq!(next, Restored::Nothing);
    assert_eq!(take_turned_off(&temp.store).unwrap(), tweaks);
    assert!(take_turned_off(&temp.store).unwrap().is_empty());
}

#[test]
fn nothing_is_set_when_the_event_log_cannot_be_read() {
    let (temp, catalog, mut card, _) = after_restart();
    let mut log = Log(Err(UnknownReason::NotSupported));
    assert!(restore(&temp.store, &catalog, &mut card, &mut log).is_err());
    assert_eq!(card.sets, 0);
}

#[test]
fn another_tools_offset_is_left_alone() {
    let (temp, catalog, mut card, _) = after_restart();
    let core: Target = serde_json::from_value(target("core")).unwrap();
    card.offsets.insert(core.place_key(), 240);
    restore(&temp.store, &catalog, &mut card, &mut Log(Ok(None))).unwrap();
    assert_eq!(card.get(&core).unwrap(), Some(240));
}

#[test]
fn the_task_exists_while_an_overclock_is_owned() {
    let (temp, catalog, mut card, _) = after_restart();
    let mut task = Task::default();
    keep(&temp.store, &catalog, &mut task).unwrap();
    assert!(task.0);
    let mut log = Log(Ok(Some(OffsetDateTime::now_utc())));
    restore(&temp.store, &catalog, &mut card, &mut log).unwrap();
    keep(&temp.store, &catalog, &mut task).unwrap();
    assert!(!task.0);
}
