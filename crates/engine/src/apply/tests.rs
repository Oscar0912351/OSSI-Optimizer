//! The tests in 05 §14 that do not need Windows: every rule of apply, undo
//! and cleanup against a fake system. The fake can fail an operation on
//! command, write a value that does not stick, and "kill the process" (a
//! panic) at the three places 05 §14 names.

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::catalog::Lifecycle;
use crate::profile::{ProbeResult, UnknownReason};
use crate::run::{RestoreOutcome, RunState};
use crate::state::tweak_states;

const SOURCE: &str = r#"sources = ["https://learn.microsoft.com/"]"#;

pub(crate) fn tweak(id: &str, tier: &str, extra: &str, ops: &[&str]) -> String {
    let mut text = format!(
        "[[tweak]]\nid = \"{id}\"\ntier = \"{tier}\"\ngroup = \"performance\"\nevidence = \"A\"\neffect = \"documented\"\nlifecycle = \"candidate\"\n{SOURCE}\n{extra}\n"
    );
    if !extra.contains("costs") {
        text.push_str("costs = []\n");
    }
    if !extra.contains("reboot") {
        text.push_str("reboot = \"none\"\n");
    }
    for op in ops {
        text.push_str(&format!("[[tweak.op]]\n{op}\n"));
    }
    text
}

pub(crate) fn reg(name: &str) -> String {
    format!("type = \"registry_value\"\nhive = \"machine\"\nkey = \"Test/Key\"\nname = \"{name}\"\nvalue = {{ dword = 1 }}")
}

/// `test.a` (one value), `test.b` (two values), `test.c` (requires `test.b`,
/// needs a restart) and `test.app` (removes a package).
pub(crate) fn catalog() -> Catalog {
    let text = [
        tweak("test.a", "optimized", "", &[&reg("A")]),
        tweak("test.b", "optimized", "", &[&reg("B1"), &reg("B2")]),
        tweak(
            "test.c",
            "allin",
            "requires = [\"test.b\"]\nreboot = \"required\"",
            &[&reg("C")],
        ),
        tweak(
            "test.app",
            "allin",
            "costs = [\"irreversible\"]",
            &["type = \"app_package\"\nfamily = \"Test.App_test\"\ninstalled = false"],
        ),
    ]
    .join("\n");
    Catalog::parse(&[("gaming", &text)]).unwrap()
}

#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) values: BTreeMap<String, OpValue>,
    pub(crate) fail_write: BTreeSet<String>,
    pub(crate) fail_restore: BTreeSet<String>,
    pub(crate) written_back: BTreeSet<String>,
    /// "Kill the process" when this write (1-based) starts.
    pub(crate) die_on_write: Option<usize>,
    /// "Kill the process" at the first read after this many writes.
    pub(crate) die_on_read_after: Option<usize>,
    pub(crate) not_elevated: bool,
    /// Reading this value fails (for example access denied or a timeout).
    pub(crate) unreadable: BTreeSet<String>,
    /// Reading this value succeeds, but the place is no longer listed.
    pub(crate) missing: BTreeSet<String>,
    /// Taking the snapshot of this value fails.
    pub(crate) fail_snapshot: BTreeSet<String>,
    /// Taking a snapshot after restoring this value says the place is gone.
    pub(crate) missing_snapshot: BTreeSet<String>,
    /// After any write, these values change as if something else wrote them.
    pub(crate) drift_on_write: BTreeMap<String, OpValue>,
    pub(crate) writes: Vec<String>,
}

fn key_of(target: &Target) -> String {
    match target {
        Target::Registry { name, .. } => name.clone(),
        Target::AppPackage { family } => family.clone(),
        Target::GpuClock { domain, .. } => format!("{domain:?}"),
        other => panic!("not in the fake: {other:?}"),
    }
}

impl Fake {
    fn with_package() -> Self {
        let mut fake = Fake::default();
        fake.values.insert(
            "Test.App_test".into(),
            OpValue::Package("Test.App_1.0.0.0_x64__test".into()),
        );
        fake
    }

    pub(crate) fn value(&self, name: &str) -> OpValue {
        self.values.get(name).cloned().unwrap_or(OpValue::Absent)
    }

    fn target(op: &Operation) -> Target {
        match op {
            Operation::RegistryValue {
                hive, key, name, ..
            } => Target::Registry {
                hive: *hive,
                key: key.clone(),
                name: name.clone(),
            },
            Operation::AppPackage { family, .. } => Target::AppPackage {
                family: family.clone(),
            },
            Operation::GpuClock { domain, .. } => Target::GpuClock {
                uuid: "GPU-1".into(),
                name: crate::profile::Probe::Known("Test".into()),
                domain: *domain,
            },
            other => panic!("not in the fake: {other:?}"),
        }
    }
}

impl OpReader for Fake {
    fn read(&mut self, op: &Operation) -> ProbeResult<Vec<OpRead>> {
        if self
            .die_on_read_after
            .is_some_and(|n| self.writes.len() >= n)
        {
            panic!("process killed between writing and verifying");
        }
        let target = Fake::target(op);
        let key = key_of(&target);
        if self.unreadable.contains(&key) {
            return Err(UnknownReason::Failed(format!("{key} cannot be read")));
        }
        if self.missing.contains(&key) {
            return Ok(Vec::new());
        }
        Ok(vec![OpRead {
            current: self.value(&key),
            target,
            default: None,
        }])
    }
}

impl OpSystem for Fake {
    fn ensure_writable(&self) -> Result<(), ApplyError> {
        if self.not_elevated {
            Err(ApplyError::NotElevated)
        } else {
            Ok(())
        }
    }

    fn snapshot(
        &mut self,
        _op: &Operation,
        target: &Target,
    ) -> Result<(OpValue, Vec<Created>), OpFailure> {
        let key = key_of(target);
        if self.fail_snapshot.contains(&key) {
            return Err(OpFailure::new(
                FailReason::AccessDenied,
                5,
                "the snapshot could not be read",
            ));
        }
        if self.missing_snapshot.contains(&key) {
            return Err(OpFailure::new(FailReason::NotFound, 2, "the place is gone"));
        }
        Ok((self.value(&key), Vec::new()))
    }

    fn write(&mut self, op: &Operation, target: &Target) -> Result<(), OpFailure> {
        let key = key_of(target);
        if self.die_on_write == Some(self.writes.len() + 1) {
            panic!("process killed before writing {key}");
        }
        if self.fail_write.contains(&key) {
            return Err(OpFailure::new(FailReason::AccessDenied, 5, "access denied"));
        }
        self.writes.push(key.clone());
        if !self.written_back.contains(&key) {
            self.values.insert(key, op.desired());
        }
        for (key, value) in &self.drift_on_write {
            self.values.insert(key.clone(), value.clone());
        }
        Ok(())
    }

    fn restore(
        &mut self,
        op: &Operation,
        snapshot: &OpSnapshot,
    ) -> Result<Option<OpValue>, OpFailure> {
        let key = key_of(&snapshot.target);
        if op.is_irreversible() {
            return Err(OpFailure::new(
                FailReason::NotRestorable,
                0,
                "cannot be undone",
            ));
        }
        if self.fail_restore.contains(&key) {
            return Err(OpFailure::new(FailReason::AccessDenied, 5, "access denied"));
        }
        self.values.insert(key, snapshot.before.clone());
        Ok(None)
    }
}

#[derive(Default)]
pub(crate) struct Points {
    begun: Vec<String>,
    ended: u32,
}

impl RestorePoints for Points {
    fn begin(&mut self, description: &str) -> RestorePoint {
        self.begun.push(description.to_owned());
        RestorePoint {
            outcome: RestoreOutcome::Created,
            sequence: Some(self.begun.len() as i64),
            created_at: None,
            code: None,
            duration_ms: None,
        }
    }

    fn end(&mut self, _point: &RestorePoint) {
        self.ended += 1;
    }
}

pub(crate) struct TempStore {
    pub(crate) path: PathBuf,
    pub(crate) store: Store,
}

impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub(crate) fn temp_store() -> TempStore {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "ossi-apply-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    TempStore {
        store: Store::unchecked(path.clone()),
        path,
    }
}

pub(crate) fn profile() -> SystemProfile {
    serde_json::from_str(include_str!("../../tests/profiles/amd_desktop.json")).unwrap()
}

pub(crate) fn scan(catalog: &Catalog, fake: &mut Fake) -> ScanResult {
    let profile = profile();
    ScanResult {
        scan_id: "test".into(),
        catalog_version: catalog.version,
        duration_ms: 0,
        states: tweak_states(&profile, catalog, fake),
        profile,
    }
}

pub(crate) fn run_plan(
    temp: &TempStore,
    catalog: &Catalog,
    fake: &mut Fake,
    kind: PlanKind,
    excluded: &[&str],
) -> Result<Run, ApplyError> {
    let scan = scan(catalog, fake);
    let excluded: Vec<String> = excluded.iter().map(|s| s.to_string()).collect();
    apply(
        &temp.store,
        catalog,
        fake,
        &mut Points::default(),
        &scan,
        kind,
        &excluded,
        None,
        &Cancel::new(),
        |_| {},
    )
}

pub(crate) fn status(run: &Run, tweak: &str) -> ItemStatus {
    run.items
        .iter()
        .find(|i| i.tweak == tweak)
        .map(|i| i.status.clone())
        .expect("tweak in run")
}

pub(crate) fn stored(temp: &TempStore, id: &str) -> Run {
    temp.store.run(id).unwrap().expect("run on disk")
}

#[test]
fn a_plan_is_snapshotted_written_verified_and_saved() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let scan = scan(&catalog, &mut fake);
    let mut points = Points::default();
    let mut progress = Vec::new();
    let run = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut points,
        &scan,
        PlanKind::Optimized,
        &[],
        None,
        &Cancel::new(),
        |update| match update {
            ApplyUpdate::Started(run) => assert_eq!(run.items.len(), 2),
            ApplyUpdate::Progress(p) if p.status != ItemStatus::Writing => {
                progress.push(p.tweak.clone())
            }
            ApplyUpdate::Progress(_) => {}
        },
    )
    .unwrap();

    assert_eq!(run.state, RunState::Completed);
    assert_eq!(status(&run, "test.a"), ItemStatus::Applied);
    assert_eq!(status(&run, "test.b"), ItemStatus::Applied);
    assert_eq!(fake.value("B2"), OpValue::Dword(1));
    let snapshot = run.items[1].snapshot.as_ref().unwrap();
    assert_eq!(snapshot.ops.len(), 2);
    assert_eq!(snapshot.ops[0].before, OpValue::Absent);
    assert_eq!(snapshot.ops[0].written, OpValue::Dword(1));
    assert_eq!(points.begun, ["OSSI Optimizer - Optimized"]);
    assert_eq!(points.ended, 1);
    assert_eq!(progress, ["test.a", "test.b"]);
    assert_eq!(stored(&temp, &run.id), run);
}

#[test]
fn the_dry_run_writes_nothing_and_creates_no_run() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::with_package();
    let scan = scan(&catalog, &mut fake);
    let dry = dry_run(
        Some(&temp.store),
        &catalog,
        &mut fake,
        &scan,
        PlanKind::AllIn,
        &[],
    )
    .unwrap();
    assert!(fake.writes.is_empty());
    assert!(temp.store.runs().unwrap().is_empty());
    let order: Vec<&str> = dry.items.iter().map(|i| i.tweak.as_str()).collect();
    // Irreversible last (05 §6), `test.c` after the tweak it requires.
    assert_eq!(order, ["test.a", "test.b", "test.c", "test.app"]);
    match &dry.items[1].outcome {
        DryOutcome::Write(changes) => assert_eq!(changes.len(), 2),
        other => panic!("expected writes, got {other:?}"),
    }
}

#[test]
fn the_engine_refuses_to_write_without_elevation() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake {
        not_elevated: true,
        ..Fake::default()
    };
    let result = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]);
    assert_eq!(result, Err(ApplyError::NotElevated));
    assert!(fake.writes.is_empty());
    assert!(temp.store.runs().unwrap().is_empty());
}

#[test]
fn only_one_apply_runs_at_a_time() {
    let temp = temp_store();
    let catalog = catalog();
    let _held = temp.store.lock().unwrap();
    let result = run_plan(
        &temp,
        &catalog,
        &mut Fake::default(),
        PlanKind::Optimized,
        &[],
    );
    assert_eq!(
        result,
        Err(ApplyError::Store {
            store: StoreError::Busy
        })
    );
}

#[test]
fn a_scan_from_another_catalogue_is_refused() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let mut scan = scan(&catalog, &mut fake);
    scan.catalog_version += 1;
    let result = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut Points::default(),
        &scan,
        PlanKind::Optimized,
        &[],
        None,
        &Cancel::new(),
        |_| {},
    );
    assert!(matches!(result, Err(ApplyError::StaleScan { .. })));
}

#[test]
fn deselecting_something_outside_the_plan_is_refused() {
    let temp = temp_store();
    let result = run_plan(
        &temp,
        &catalog(),
        &mut Fake::default(),
        PlanKind::Optimized,
        &["test.c"],
    );
    assert_eq!(
        result,
        Err(ApplyError::NotInPlan {
            id: "test.c".into()
        })
    );
}

#[test]
fn a_failing_operation_rolls_back_its_tweak_and_the_plan_goes_on() {
    let temp = temp_store();
    let mut fake = Fake::default();
    fake.fail_write.insert("B2".into());
    let run = run_plan(&temp, &catalog(), &mut fake, PlanKind::AllIn, &[]).unwrap();

    assert_eq!(status(&run, "test.a"), ItemStatus::Applied);
    assert_eq!(status(&run, "test.b"), ItemStatus::Failed);
    let error = run.items[1].error.as_ref().unwrap();
    assert_eq!((error.op, error.phase), (1, OpPhase::Write));
    assert_eq!(error.reason, FailReason::AccessDenied);
    // B1 was written, then restored to absent.
    assert_eq!(fake.value("B1"), OpValue::Absent);
    // `test.c` requires `test.b` (05 §7.3).
    assert_eq!(
        status(&run, "test.c"),
        ItemStatus::Skipped(SkipCause::RequiresFailed("test.b".into()))
    );
}

#[test]
fn a_value_that_does_not_stick_is_a_failure_not_a_success() {
    let temp = temp_store();
    let mut fake = Fake::default();
    fake.written_back.insert("A".into());
    let run = run_plan(&temp, &catalog(), &mut fake, PlanKind::Optimized, &[]).unwrap();
    assert_eq!(status(&run, "test.a"), ItemStatus::Failed);
    let error = run.items[0].error.as_ref().unwrap();
    assert_eq!(
        (error.phase, error.reason),
        (OpPhase::Verify, FailReason::WrittenBack)
    );
}

#[test]
fn a_failing_rollback_stops_the_run() {
    let temp = temp_store();
    let mut fake = Fake::with_package();
    fake.fail_write.insert("B2".into());
    fake.fail_restore.insert("B1".into());
    let catalog = catalog();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(status(&run, "test.b"), ItemStatus::FailedNotRestored);
    let error = run.items[1].error.as_ref().unwrap();
    assert_eq!((error.op, error.phase), (0, OpPhase::Restore));
    assert_eq!(status(&run, "test.c"), ItemStatus::Cancelled);
    assert_eq!(status(&run, "test.app"), ItemStatus::Cancelled);
    assert_eq!(
        fake.value("Test.App_test"),
        Fake::with_package().value("Test.App_test")
    );
}

#[test]
fn a_cancelled_run_leaves_the_rest_untouched() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let scan = scan(&catalog, &mut fake);
    let cancel = Cancel::new();
    cancel.cancel();
    let run = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut Points::default(),
        &scan,
        PlanKind::Optimized,
        &[],
        None,
        &cancel,
        |_| {},
    )
    .unwrap();
    assert!(run.items.iter().all(|i| i.status == ItemStatus::Cancelled));
    assert!(fake.writes.is_empty());
}

/// Runs `test.b` alone and "kills the process" where the fake says.
fn interrupted(fake: &mut Fake) -> (TempStore, Catalog, String) {
    let temp = temp_store();
    let catalog = catalog();
    let scan = scan(&catalog, fake);
    let result = catch_unwind(AssertUnwindSafe(|| {
        apply(
            &temp.store,
            &catalog,
            fake,
            &mut Points::default(),
            &scan,
            PlanKind::Optimized,
            &["test.a".to_owned()],
            None,
            &Cancel::new(),
            |_| {},
        )
    }));
    assert!(result.is_err(), "the fake should have killed the run");
    let id = temp.store.runs().unwrap()[0].id.clone();
    (temp, catalog, id)
}

fn cleaned_up(temp: &TempStore, catalog: &Catalog, fake: &mut Fake, id: &str) -> Run {
    fake.die_on_write = None;
    fake.die_on_read_after = None;
    let closed = recover(&temp.store, catalog, fake, &mut Points::default()).unwrap();
    assert_eq!(closed, [id]);
    let run = stored(temp, id);
    assert_eq!(run.state, RunState::Interrupted);
    run
}

#[test]
fn killed_between_snapshot_and_write_is_restored_as_failed() {
    let mut fake = Fake {
        die_on_write: Some(1),
        ..Fake::default()
    };
    let (temp, catalog, id) = interrupted(&mut fake);
    assert_eq!(stored(&temp, &id).items[0].status, ItemStatus::Writing);
    let run = cleaned_up(&temp, &catalog, &mut fake, &id);
    assert_eq!(run.items[0].status, ItemStatus::Failed);
    assert_eq!(
        run.items[0].error.as_ref().unwrap().reason,
        FailReason::Interrupted
    );
    assert_eq!(fake.value("B1"), OpValue::Absent);
}

#[test]
fn killed_between_two_operations_restores_the_first() {
    let mut fake = Fake {
        die_on_write: Some(2),
        ..Fake::default()
    };
    let (temp, catalog, id) = interrupted(&mut fake);
    assert_eq!(fake.value("B1"), OpValue::Dword(1));
    let run = cleaned_up(&temp, &catalog, &mut fake, &id);
    assert_eq!(run.items[0].status, ItemStatus::Failed);
    assert_eq!(fake.value("B1"), OpValue::Absent);
    assert_eq!(fake.value("B2"), OpValue::Absent);
}

#[test]
fn killed_between_writing_and_verifying_is_confirmed() {
    let mut fake = Fake {
        die_on_read_after: Some(2),
        ..Fake::default()
    };
    let (temp, catalog, id) = interrupted(&mut fake);
    let run = cleaned_up(&temp, &catalog, &mut fake, &id);
    assert_eq!(run.items[0].status, ItemStatus::Applied);
    assert_eq!(fake.value("B2"), OpValue::Dword(1));
}

#[test]
fn cleanup_runs_before_the_next_apply() {
    let mut fake = Fake {
        die_on_write: Some(2),
        ..Fake::default()
    };
    let (temp, catalog, id) = interrupted(&mut fake);
    fake.die_on_write = None;
    let next = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    assert_eq!(stored(&temp, &id).state, RunState::Interrupted);
    assert_eq!(status(&next, "test.b"), ItemStatus::Applied);
}

#[test]
fn undoing_a_place_that_is_gone_is_already_restored_when_there_was_nothing_before() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.x", "", &reg("X"));
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    fake.missing.insert("X".into());
    let report = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].status, UndoStatus::Restored);
    assert!(report.items[0].error.is_none());
    let saved = stored(&temp, &run.id);
    assert_eq!(saved.undo[0].status, UndoStatus::Restored);
    assert_eq!(saved.undo[0].released, [0]);
    assert!(owned(&temp.store.runs().unwrap(), &catalog).is_empty());
}

#[test]
fn undoing_a_place_that_is_gone_after_someone_else_held_it_releases_it() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.x", "", &reg("X"));
    let mut fake = Fake::default();
    fake.values.insert("X".into(), OpValue::Dword(0));
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    fake.missing.insert("X".into());
    let report = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].status, UndoStatus::ChangedByOthers);
    assert!(report.items[0].error.is_none());
    let saved = stored(&temp, &run.id);
    assert_eq!(saved.undo[0].status, UndoStatus::ChangedByOthers);
    assert_eq!(saved.undo[0].released, [0]);
    assert!(owned(&temp.store.runs().unwrap(), &catalog).is_empty());
}

#[test]
fn undo_restores_the_original_and_releases_ownership() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    fake.values.insert("A".into(), OpValue::Dword(0));
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();

    let report = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    let statuses: Vec<(&str, UndoStatus)> = report
        .items
        .iter()
        .map(|i| (i.tweak.as_str(), i.status))
        .collect();
    // Newest first.
    assert_eq!(
        statuses,
        [
            ("test.b", UndoStatus::Restored),
            ("test.a", UndoStatus::Restored)
        ]
    );
    assert_eq!(fake.value("A"), OpValue::Dword(0));
    assert_eq!(fake.value("B1"), OpValue::Absent);
    // Undoing a whole run does not deselect (B33).
    assert!(temp.store.preferences().unwrap().excluded.is_empty());
    // Nothing is owned any more.
    let again = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    assert!(again.items.is_empty());
}

#[test]
fn undoing_one_tweak_deselects_it_from_then_on() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    let only = ["test.a".to_owned()];
    let report = undo(
        &temp.store,
        &catalog,
        &mut fake,
        &run.id,
        Some(&only),
        false,
    )
    .unwrap();
    assert_eq!(report.items.len(), 1);
    assert_eq!(fake.value("B1"), OpValue::Dword(1));
    assert!(temp
        .store
        .preferences()
        .unwrap()
        .excluded
        .contains("test.a"));
    // The next plan leaves it out.
    let scan = scan(&catalog, &mut fake);
    let plans = planner::build_plans(&scan, &catalog, &temp.store.preferences().unwrap());
    let item = plans
        .optimized
        .items
        .iter()
        .find(|i| i.tweak == "test.a")
        .unwrap();
    assert!(!item.selected);
}

#[test]
fn a_value_changed_by_something_else_is_not_touched() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    fake.values.insert("A".into(), OpValue::Dword(7));

    let report = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    let a = report.items.iter().find(|i| i.tweak == "test.a").unwrap();
    assert_eq!(a.status, UndoStatus::Drifted);
    assert_eq!(fake.value("A"), OpValue::Dword(7));

    // "Restore original anyway", for that one tweak only.
    let only = ["test.a".to_owned()];
    assert_eq!(
        undo(&temp.store, &catalog, &mut fake, &run.id, None, true),
        Err(ApplyError::ForceNeedsOneTweak)
    );
    let forced = undo(&temp.store, &catalog, &mut fake, &run.id, Some(&only), true).unwrap();
    assert_eq!(forced.items[0].status, UndoStatus::Restored);
    assert_eq!(fake.value("A"), OpValue::Absent);
}

#[test]
fn ownership_follows_the_four_cases() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    // Not owned and already as wanted: left alone, never owned.
    fake.values.insert("B1".into(), OpValue::Dword(1));
    fake.values.insert("B2".into(), OpValue::Dword(1));
    let first_scan = scan(&catalog, &mut fake);
    let first = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    assert!(first.items.iter().all(|i| i.tweak != "test.b"));

    // Owned and as written: nothing happens, also with the old scan.
    let second = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut Points::default(),
        &first_scan,
        PlanKind::Optimized,
        &[],
        None,
        &Cancel::new(),
        |_| {},
    )
    .unwrap();
    assert_eq!(
        status(&second, "test.a"),
        ItemStatus::Skipped(SkipCause::AlreadySet)
    );

    // Owned, but changed by something else: the old ownership closes and
    // the new value becomes the original.
    fake.values.insert("A".into(), OpValue::Dword(5));
    let third = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    assert_eq!(status(&third, "test.a"), ItemStatus::Applied);
    let closed = stored(&temp, &first.id);
    assert_eq!(closed.undo[0].status, UndoStatus::ChangedByOthers);

    let report = undo_all(&temp.store, &catalog, &mut fake).unwrap();
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].run, third.id);
    assert_eq!(fake.value("A"), OpValue::Dword(5));
    assert_eq!(fake.value("B1"), OpValue::Dword(1));
}

#[test]
fn undo_all_goes_newest_first_and_keeps_deselections() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let older = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &["test.b"]).unwrap();
    let newer = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    let report = undo_all(&temp.store, &catalog, &mut fake).unwrap();
    let runs: Vec<&str> = report.items.iter().map(|i| i.run.as_str()).collect();
    assert_eq!(runs, [newer.id.as_str(), older.id.as_str()]);
    assert_eq!(fake.value("A"), OpValue::Absent);
    assert!(temp.store.preferences().unwrap().excluded.is_empty());
}

#[test]
fn what_cannot_be_undone_comes_last_and_says_so() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::with_package();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(run.items.last().unwrap().tweak, "test.app");
    assert_eq!(run.items.last().unwrap().phase, 3);
    assert_eq!(fake.value("Test.App_test"), OpValue::Absent);
    let report = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    let app = report.items.iter().find(|i| i.tweak == "test.app").unwrap();
    assert_eq!(app.status, UndoStatus::NotRestorable);
}

#[test]
fn a_run_waiting_for_a_restart_blocks_the_next_until_undone() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(status(&run, "test.c"), ItemStatus::PendingReboot);
    assert_eq!(run.state, RunState::PendingReboot);

    fake.values.insert("A".into(), OpValue::Dword(9));
    let blocked = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]);
    assert_eq!(
        blocked,
        Err(ApplyError::PendingReboot {
            run: run.id.clone()
        })
    );

    let report = undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    assert_eq!(report.reboot, Reboot::Required);
    assert_eq!(stored(&temp, &run.id).state, RunState::Completed);
    assert!(run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).is_ok());
}

#[test]
fn a_changed_operation_under_the_same_id_is_never_restored() {
    let temp = temp_store();
    let mut fake = Fake::default();
    let run = run_plan(
        &temp,
        &catalog(),
        &mut fake,
        PlanKind::Optimized,
        &["test.b"],
    )
    .unwrap();
    let changed = Catalog::parse(&[(
        "gaming",
        &tweak("test.a", "optimized", "", &[&reg("Other")]),
    )])
    .unwrap();
    let report = undo(&temp.store, &changed, &mut fake, &run.id, None, false).unwrap();
    assert_eq!(report.items[0].status, UndoStatus::Failed);
    assert_eq!(
        report.items[0].error.as_ref().unwrap().reason,
        FailReason::CatalogChanged
    );
    assert_eq!(fake.value("A"), OpValue::Dword(1));
}

#[test]
fn the_history_lists_runs_newest_first() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let older = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &["test.b"]).unwrap();
    let newer = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    let history = history(&temp.store).unwrap();
    assert_eq!(history[0].id, newer.id);
    assert_eq!(history[1].id, older.id);
    assert_eq!(history[0].applied, 1);
    assert_eq!(history[1].restore_point, Some(RestoreOutcome::Created));
}

#[test]
fn a_data_folder_made_by_an_ordinary_user_is_refused() {
    let temp = temp_store();
    let result = Store::check_at(&temp.path);
    assert!(
        matches!(result, Err(StoreError::NotTrusted { .. })),
        "{result:?}"
    );
}

#[test]
fn owned_lists_what_undo_can_restore_until_it_is_undone() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    let all = owned(&temp.store.runs().unwrap(), &catalog);
    assert_eq!(all[&run.id].undoable, ["test.a", "test.b"]);
    assert!(all[&run.id].irreversible.is_empty());
    let report = report(&temp.store, &catalog, &run.id).unwrap().unwrap();
    assert_eq!(report.owned, all[&run.id]);
    assert!(report.comparisons.is_none());

    undo_all(&temp.store, &catalog, &mut fake).unwrap();
    assert!(owned(&temp.store.runs().unwrap(), &catalog).is_empty());
    let history = overview(&temp.store, &catalog).unwrap();
    assert_eq!(history.runs.len(), 1);
    assert!(history.owned.is_empty());
}

#[test]
fn the_after_measurement_needs_a_before_and_a_finished_run() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let mut run = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    assert_eq!(after(&run), After::Nothing);

    let at = OffsetDateTime::now_utc();
    run.measurements.before = Some(Measurement::skipped(Phase::Before, at));
    assert_eq!(after(&run), After::Nothing);

    let mut before = Measurement::skipped(Phase::Before, at);
    before.status = crate::measure::MeasureStatus::Ok;
    run.measurements.before = Some(before);
    assert_eq!(
        after(&run),
        After::Measure {
            settle: crate::measure::Settle::Seconds(10),
            since: None
        }
    );

    run.items[0].status = ItemStatus::PendingSignOut;
    assert_eq!(after(&run), After::Nothing);

    run.items[0].status = ItemStatus::Applied;
    run.confirmed_at = Some(at);
    assert_eq!(
        after(&run),
        After::Measure {
            settle: crate::measure::Settle::Uptime,
            since: run.finished_at
        }
    );

    run.measurements.after = Some(Measurement::skipped(Phase::After, at));
    assert_eq!(after(&run), After::Nothing);

    run.measurements.after = None;
    run.undo.push(UndoRecord {
        at,
        tweak: run.items[0].tweak.clone(),
        status: UndoStatus::Restored,
        released: vec![0],
        error: None,
        after_crash: false,
    });
    assert_eq!(
        after(&run),
        After::Nothing,
        "an undone run is not measured after"
    );
}

#[test]
fn set_excluded_updates_preferences_atomically_and_preserves_state_on_error() {
    let temp = temp_store();
    let catalog = catalog();

    let saved = set_excluded(
        &temp.store,
        &catalog,
        &["test.a".into(), "test.a".into(), "test.b/StartupApp".into()],
        true,
    )
    .unwrap();
    assert_eq!(
        saved.excluded.iter().cloned().collect::<Vec<_>>(),
        vec!["test.a", "test.b/StartupApp"]
    );

    // Invalid entry in a batch leaves previous preferences intact on disk.
    let err = set_excluded(
        &temp.store,
        &catalog,
        &["test.b".into(), "unknown.tweak".into()],
        true,
    );
    assert_eq!(
        err,
        Err(ApplyError::InvalidExclusion {
            id: "unknown.tweak".into()
        })
    );
    assert_eq!(temp.store.preferences().unwrap(), saved);

    // Lock contention rejects the update without modifying preferences.
    let guard = temp.store.lock().unwrap();
    let locked = set_excluded(&temp.store, &catalog, &["test.a".into()], false);
    assert!(matches!(
        locked,
        Err(ApplyError::Store {
            store: StoreError::Busy
        })
    ));
    drop(guard);
    assert_eq!(temp.store.preferences().unwrap(), saved);

    // Removing all exclusions in one batch works.
    let cleared = set_excluded(
        &temp.store,
        &catalog,
        &["test.a".into(), "test.b/StartupApp".into()],
        false,
    )
    .unwrap();
    assert!(cleared.excluded.is_empty());
    assert!(temp.store.preferences().unwrap().excluded.is_empty());

    // Simulated file-write failure leaves existing preferences untouched.
    set_excluded(&temp.store, &catalog, &["test.a".into()], true).unwrap();
    let blocked_dir = temp.path.join("preferences.json.tmp");
    std::fs::create_dir_all(&blocked_dir).unwrap();
    let write_failed = set_excluded(&temp.store, &catalog, &["test.b".into()], true);
    assert!(matches!(write_failed, Err(ApplyError::Store { .. })));
    std::fs::remove_dir_all(&blocked_dir).unwrap();
    assert_eq!(
        temp.store
            .preferences()
            .unwrap()
            .excluded
            .iter()
            .cloned()
            .collect::<Vec<_>>(),
        vec!["test.a"]
    );
}

#[test]
fn apply_rejects_mismatched_plan_revision_without_writes_or_runs() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let scan = scan(&catalog, &mut fake);
    let reviewed = crate::planner::build_plans(&scan, &catalog, &Preferences::default());

    // Preferences change between preview and apply.
    set_excluded(&temp.store, &catalog, &["test.b".into()], true).unwrap();

    let mut points = Points::default();
    let err = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut points,
        &scan,
        PlanKind::Optimized,
        &[],
        Some(&reviewed.optimized.revision),
        &Cancel::new(),
        |_| {},
    );
    let updated = crate::planner::build_plans(&scan, &catalog, &temp.store.preferences().unwrap());
    assert_eq!(
        err,
        Err(ApplyError::PlanChanged {
            expected: reviewed.optimized.revision.clone(),
            actual: updated.optimized.revision.clone(),
        })
    );
    assert!(fake.writes.is_empty());
    assert!(points.begun.is_empty());
    assert!(temp.store.runs().unwrap().is_empty());

    // Applying with the refreshed revision succeeds and writes only the selected tweak.
    let run = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut points,
        &scan,
        PlanKind::Optimized,
        &[],
        Some(&updated.optimized.revision),
        &Cancel::new(),
        |_| {},
    )
    .unwrap();
    assert_eq!(run.items.len(), 1);
    assert_eq!(run.items[0].tweak, "test.a");
    assert_eq!(status(&run, "test.a"), ItemStatus::Applied);
}

#[test]
fn apply_recovers_interrupted_run_even_when_plan_revision_mismatches() {
    let mut fake = Fake {
        die_on_write: Some(2),
        ..Fake::default()
    };
    let (temp, catalog, old_id) = interrupted(&mut fake);
    fake.die_on_write = None;
    let scan = scan(&catalog, &mut fake);
    let mut points = Points::default();

    let err = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut points,
        &scan,
        PlanKind::Optimized,
        &[],
        Some("stale-revision"),
        &Cancel::new(),
        |_| {},
    );
    assert!(matches!(err, Err(ApplyError::PlanChanged { .. })));
    assert_eq!(stored(&temp, &old_id).state, RunState::Interrupted);
    assert_eq!(fake.value("B1"), OpValue::Absent);
    assert_eq!(temp.store.runs().unwrap().len(), 1);
    assert!(points.begun.is_empty());
}

fn seed_synthetic_runs(store: &Store, catalog: &Catalog, count: usize) -> String {
    let tweaks: Vec<&str> = ["test.a", "test.b"]
        .into_iter()
        .filter(|id| catalog.get(id).is_some())
        .collect();
    let base = OffsetDateTime::UNIX_EPOCH + time::Duration::days(20_000);
    let mut last_id = String::new();
    for idx in 0..count {
        let id = format!("0194{:012x}", idx + 1);
        let at = base + time::Duration::seconds(idx as i64 * 60);
        let items = tweaks
            .iter()
            .map(|id| {
                let target = Fake::target(&catalog.get(id).unwrap().ops[0]);
                RunItem {
                    tweak: (*id).to_owned(),
                    phase: 1,
                    status: ItemStatus::Applied,
                    snapshot: Some(crate::run::Snapshot {
                        taken_at: at,
                        ops: vec![crate::run::OpSnapshot {
                            op: 0,
                            kind: "registry".into(),
                            target,
                            before: OpValue::Dword(0),
                            written: OpValue::Dword(1),
                            created: Vec::new(),
                        }],
                    }),
                    error: None,
                }
            })
            .collect();
        let undo = if idx % 5 == 0 {
            vec![UndoRecord {
                at: at + time::Duration::seconds(30),
                tweak: tweaks[0].to_owned(),
                status: UndoStatus::Restored,
                released: vec![0],
                error: None,
                after_crash: false,
            }]
        } else {
            Vec::new()
        };
        let run = Run {
            id: id.clone(),
            schema: 1,
            plan: PlanKind::Optimized,
            scan_id: format!("scan-{idx}"),
            catalog_version: catalog.version,
            started_at: at,
            finished_at: Some(at + time::Duration::seconds(2)),
            state: RunState::Completed,
            restore_point: Some(crate::run::RestorePoint {
                outcome: RestoreOutcome::Created,
                sequence: Some(idx as i64 + 1),
                created_at: Some(at),
                code: None,
                duration_ms: Some(400),
            }),
            items,
            measurements: Default::default(),
            undo,
            confirmed_at: Some(at + time::Duration::seconds(2)),
            reopen: None,
        };
        store.save_run(&run).unwrap();
        last_id = id;
    }
    last_id
}

/// Mild first, then Hard on top: undo always ends at stock, also when a
/// restart has dropped the offset already.
#[test]
fn an_overclock_is_undone_to_stock() {
    let clock = |mhz| format!("type = \"gpu_clock\"\ndomain = \"core\"\noffset_mhz = {mhz}");
    let text = [
        tweak("gaming.mild", "extreme", "", &[&clock(100)]),
        tweak(
            "gaming.hard",
            "extreme",
            "optional = true\nreplaces = [\"gaming.mild\"]",
            &[&clock(175)],
        ),
    ]
    .join("\n");
    let catalog = Catalog::parse(&[("gaming", &text)]).unwrap();
    let stock = OpValue::Megahertz(0);
    for restarted in [false, true] {
        let temp = temp_store();
        let mut fake = Fake::default();
        fake.values.insert("Core".into(), stock.clone());
        run_plan(&temp, &catalog, &mut fake, PlanKind::Extreme, &[]).unwrap();
        assert_eq!(fake.value("Core"), OpValue::Megahertz(100));

        set_excluded(&temp.store, &catalog, &["gaming.hard".into()], false).unwrap();
        let run = run_plan(&temp, &catalog, &mut fake, PlanKind::Extreme, &[]).unwrap();
        assert_eq!(status(&run, "gaming.hard"), ItemStatus::Applied);
        assert_eq!(fake.value("Core"), OpValue::Megahertz(175));

        if restarted {
            fake.values.insert("Core".into(), stock.clone());
        }
        let only = ["gaming.hard".to_owned()];
        let undone = undo(
            &temp.store,
            &catalog,
            &mut fake,
            &run.id,
            Some(&only),
            false,
        )
        .unwrap();
        assert_eq!(undone.items[0].status, UndoStatus::Restored);
        assert_eq!(fake.value("Core"), stock);
        assert!(temp.store.preferences().unwrap().included.is_empty());
    }
}

#[test]
fn history_and_report_stay_consistent_across_ten_synthetic_runs() {
    let temp = temp_store();
    let catalog = catalog();
    let last_id = seed_synthetic_runs(&temp.store, &catalog, 10);
    let hist = overview(&temp.store, &catalog).unwrap();
    assert_eq!(hist.runs.len(), 10);
    assert_eq!(hist.runs[0].id, last_id);
    let rep = report(&temp.store, &catalog, &last_id).unwrap().unwrap();
    assert_eq!(rep.run.id, last_id);
    assert_eq!(rep.owned.undoable.len(), 2);
}

fn single_tweak_catalog(id: &str, extra: &str, op: &str) -> Catalog {
    let text = tweak(id, "allin", extra, &[op]);
    Catalog::parse(&[("gaming", &text)]).unwrap()
}

#[test]
fn a_run_waiting_only_for_sign_out_blocks_apply_until_undone() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.s", "reboot = \"sign_out\"", &reg("S"));
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(status(&run, "test.s"), ItemStatus::PendingSignOut);
    assert_eq!(run.state, RunState::PendingReboot);
    assert_eq!(
        crate::reboot::waiting(&temp.store).unwrap().map(|r| r.id),
        Some(run.id.clone())
    );

    // A second run may not start while this one waits for the sign-out.
    let blocked = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]);
    assert_eq!(
        blocked,
        Err(ApplyError::PendingReboot {
            run: run.id.clone()
        })
    );

    // Undoing every owned operation releases the wait.
    undo(&temp.store, &catalog, &mut fake, &run.id, None, false).unwrap();
    let saved = stored(&temp, &run.id);
    assert_eq!(saved.state, RunState::Completed);
    assert_eq!(saved.summary().pending, 0);
    assert_eq!(crate::reboot::waiting(&temp.store).unwrap(), None);
    assert!(run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).is_ok());
}

#[test]
fn undo_keeps_a_run_waiting_until_every_pending_tweak_is_released() {
    let temp = temp_store();
    let text = [
        tweak("test.r", "allin", "reboot = \"required\"", &[&reg("R")]),
        tweak("test.s", "allin", "reboot = \"sign_out\"", &[&reg("S")]),
    ]
    .join("\n");
    let catalog = Catalog::parse(&[("gaming", &text)]).unwrap();
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(run.state, RunState::PendingReboot);
    assert_eq!(run.summary().pending, 2);

    // Undoing the sign-out tweak leaves the restart tweak waiting.
    let only_s = ["test.s".to_owned()];
    undo(
        &temp.store,
        &catalog,
        &mut fake,
        &run.id,
        Some(&only_s),
        false,
    )
    .unwrap();
    assert_eq!(stored(&temp, &run.id).state, RunState::PendingReboot);
    assert_eq!(stored(&temp, &run.id).summary().pending, 1);
    assert_eq!(
        crate::reboot::waiting(&temp.store).unwrap().map(|r| r.id),
        Some(run.id.clone())
    );

    // Undoing the restart tweak as well releases the whole run.
    let only_r = ["test.r".to_owned()];
    undo(
        &temp.store,
        &catalog,
        &mut fake,
        &run.id,
        Some(&only_r),
        false,
    )
    .unwrap();
    let saved = stored(&temp, &run.id);
    assert_eq!(saved.state, RunState::Completed);
    assert_eq!(saved.summary().pending, 0);
    assert_eq!(crate::reboot::waiting(&temp.store).unwrap(), None);
}

#[test]
fn recovering_a_written_reboot_tweak_leaves_the_run_waiting_for_restart() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.r", "reboot = \"required\"", &reg("R"));
    let mut fake = Fake {
        die_on_read_after: Some(1),
        ..Fake::default()
    };
    let scan_result = scan(&catalog, &mut fake);
    let result = catch_unwind(AssertUnwindSafe(|| {
        apply(
            &temp.store,
            &catalog,
            &mut fake,
            &mut Points::default(),
            &scan_result,
            PlanKind::AllIn,
            &[],
            None,
            &Cancel::new(),
            |_| {},
        )
    }));
    assert!(result.is_err(), "the fake should have killed the run");
    let id = temp.store.runs().unwrap()[0].id.clone();
    fake.die_on_read_after = None;

    let closed = recover(&temp.store, &catalog, &mut fake, &mut Points::default()).unwrap();
    assert_eq!(closed, vec![id.clone()]);
    let saved = stored(&temp, &id);
    assert_eq!(saved.items[0].status, ItemStatus::PendingReboot);
    assert_eq!(saved.state, RunState::PendingReboot);
    assert_eq!(saved.summary().pending, 1);
    assert_eq!(
        crate::reboot::waiting(&temp.store).unwrap().map(|r| r.id),
        Some(id)
    );
}

#[test]
fn recovering_a_written_sign_out_tweak_leaves_the_run_waiting() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.s", "reboot = \"sign_out\"", &reg("S"));
    let mut fake = Fake {
        die_on_read_after: Some(1),
        ..Fake::default()
    };
    let scan_result = scan(&catalog, &mut fake);
    let result = catch_unwind(AssertUnwindSafe(|| {
        apply(
            &temp.store,
            &catalog,
            &mut fake,
            &mut Points::default(),
            &scan_result,
            PlanKind::AllIn,
            &[],
            None,
            &Cancel::new(),
            |_| {},
        )
    }));
    assert!(result.is_err(), "the fake should have killed the run");
    let id = temp.store.runs().unwrap()[0].id.clone();
    fake.die_on_read_after = None;

    let closed = recover(&temp.store, &catalog, &mut fake, &mut Points::default()).unwrap();
    assert_eq!(closed, vec![id.clone()]);
    let saved = stored(&temp, &id);
    assert_eq!(saved.items[0].status, ItemStatus::PendingSignOut);
    assert_eq!(saved.state, RunState::PendingReboot);
    assert_eq!(
        crate::reboot::waiting(&temp.store).unwrap().map(|r| r.id),
        Some(id)
    );
}

#[test]
fn rollback_treats_a_gone_place_by_what_was_there_before() {
    let catalog = single_tweak_catalog("test.x", "", &reg("X"));
    let Some(tweak) = catalog.get("test.x") else {
        panic!("test.x is in the test catalogue");
    };
    for (before, want_changed) in [(OpValue::Absent, false), (OpValue::Dword(0), true)] {
        let mut fake = Fake::default();
        fake.values.insert("X".into(), OpValue::Dword(1));
        fake.missing_snapshot.insert("X".into());
        let snap = OpSnapshot {
            op: 0,
            kind: tweak.ops[0].kind().to_owned(),
            target: Fake::target(&tweak.ops[0]),
            before,
            written: OpValue::Dword(1),
            created: Vec::new(),
        };
        let want = if want_changed {
            Rollback::ChangedByOthers
        } else {
            Rollback::Restored
        };
        assert_eq!(rollback(&mut fake, tweak, &[snap]), Ok(want));
    }
}

#[test]
fn verifying_a_multi_op_tweak_checks_operations_that_were_already_set() {
    let temp = temp_store();
    let mut fake = Fake::default();
    fake.values.insert("X".into(), OpValue::Dword(1));
    fake.drift_on_write.insert("X".into(), OpValue::Dword(0));
    let text = tweak("test.multi", "allin", "", &[&reg("X"), &reg("Z")]);
    let catalog = Catalog::parse(&[("gaming", &text)]).unwrap();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(status(&run, "test.multi"), ItemStatus::Failed);
    let error = run.items[0].error.as_ref().unwrap();
    assert_eq!(
        (error.op, error.phase, error.reason),
        (0, OpPhase::Verify, FailReason::WrittenBack)
    );
    assert_eq!(fake.value("Z"), OpValue::Absent);
    assert_eq!(fake.value("X"), OpValue::Dword(0));
}

#[test]
fn a_failed_snapshot_leaves_the_earlier_runs_ownership_alone() {
    let temp = temp_store();
    let first_catalog = single_tweak_catalog("test.x", "", &reg("X"));
    let mut fake = Fake::default();
    let first = run_plan(&temp, &first_catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(fake.value("X"), OpValue::Dword(1));

    // Something else changes the value that the first run owns.
    fake.values.insert("X".into(), OpValue::Dword(5));
    fake.writes.clear();
    fake.fail_snapshot.insert("Z".into());
    let text = tweak("test.multi", "allin", "", &[&reg("X"), &reg("Z")]);
    let second_catalog = Catalog::parse(&[("gaming", &text)]).unwrap();
    let second = run_plan(&temp, &second_catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert!(matches!(
        status(&second, "test.multi"),
        ItemStatus::Skipped(SkipCause::Unknown(_))
    ));
    assert!(fake.writes.is_empty());
    assert!(stored(&temp, &first.id).undo.is_empty());
    let owners = owned(&temp.store.runs().unwrap(), &first_catalog);
    assert!(owners[&first.id].undoable.contains(&"test.x".to_owned()));
    assert!(!owners
        .values()
        .any(|owned| owned.undoable.contains(&"test.multi".to_owned())));
}

#[test]
fn the_snapshot_before_a_write_is_flushed_to_disk() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.x", "", &reg("X"));
    let mut fake = Fake::default();
    temp.store.clear_saves();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    let run_file = format!("{}.json", run.id);
    let saves: Vec<_> = temp
        .store
        .saves()
        .into_iter()
        .filter(|(path, _)| path.file_name().and_then(|n| n.to_str()) == Some(&run_file))
        .collect();
    assert_eq!(
        saves.len(),
        5,
        "started, restore point, snapshot, result, end"
    );
    assert!(
        saves.iter().all(|(_, durable)| *durable),
        "every state change of the run must survive a power cut: {saves:?}"
    );

    // Cancelling the rest of the plan is saved durably too.
    temp.store.clear_saves();
    let scan = scan(&catalog, &mut fake);
    let cancel = Cancel::new();
    cancel.cancel();
    let cancelled = apply(
        &temp.store,
        &catalog,
        &mut fake,
        &mut Points::default(),
        &scan,
        PlanKind::AllIn,
        &[],
        None,
        &cancel,
        |_| {},
    )
    .unwrap();
    let run_file = format!("{}.json", cancelled.id);
    let saves: Vec<_> = temp
        .store
        .saves()
        .into_iter()
        .filter(|(path, _)| path.file_name().and_then(|n| n.to_str()) == Some(&run_file))
        .collect();
    assert!(
        saves.iter().all(|(_, durable)| *durable),
        "a cancelled run must survive a power cut: {saves:?}"
    );
}

#[test]
fn closing_earlier_ownership_is_flushed_after_the_new_snapshot() {
    let temp = temp_store();
    let catalog = single_tweak_catalog("test.x", "", &reg("X"));
    let mut fake = Fake::default();
    let first = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();
    fake.values.insert("X".into(), OpValue::Dword(5));
    temp.store.clear_saves();
    let second = run_plan(&temp, &catalog, &mut fake, PlanKind::AllIn, &[]).unwrap();

    let log = temp.store.saves();
    let first_file = format!("{}.json", first.id);
    let release = log
        .iter()
        .position(|(path, _)| path.file_name().and_then(|n| n.to_str()) == Some(&first_file))
        .expect("the earlier run was saved when its ownership closed");
    assert!(log[release].1, "closing ownership must be flushed");
    let new_before: Vec<_> = log[..release]
        .iter()
        .filter(|(path, _)| path.file_name().and_then(|n| n.to_str()) != Some(&first_file))
        .collect();
    assert!(
        new_before.len() >= 3,
        "started, restore point and the new snapshot come before the old owner is released: {log:?}"
    );
    assert!(new_before.iter().all(|(_, durable)| *durable));
    assert!(log.iter().all(|(_, durable)| *durable));
    assert_eq!(stored(&temp, &first.id).undo[0].released, [0]);
    assert_eq!(stored(&temp, &first.id).undo[0].tweak, "test.x");
    assert_eq!(
        stored(&temp, &second.id).items[0].status,
        ItemStatus::Applied
    );
}

#[test]
fn a_corrupt_run_file_is_moved_aside_and_does_not_break_history() {
    let temp = temp_store();
    let catalog = catalog();
    let mut fake = Fake::default();
    let run = run_plan(&temp, &catalog, &mut fake, PlanKind::Optimized, &[]).unwrap();
    let corrupt_id = "0000000000000001";
    assert_ne!(corrupt_id, run.id);
    let corrupt = temp.path.join("runs").join(format!("{corrupt_id}.json"));
    std::fs::write(&corrupt, "{ this is not a run").unwrap();

    let runs = temp.store.runs().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run.id);
    assert!(!corrupt.exists(), "the damaged file was left in runs");
    let moved = temp
        .path
        .join("runs-corrupt")
        .join(format!("{corrupt_id}.json"));
    assert_eq!(
        std::fs::read_to_string(&moved).unwrap(),
        "{ this is not a run"
    );

    let history = overview(&temp.store, &catalog).unwrap();
    assert_eq!(history.runs.len(), 1);
}

#[test]
#[ignore = "benchmark: run with --release -- --ignored --nocapture"]
fn benchmark_history_scale_10_100_1000() {
    use std::time::Instant;

    fn stats(mut samples: Vec<f64>) -> (f64, f64) {
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        let p95_idx = ((samples.len() as f64) * 0.95).ceil() as usize;
        let p95 = samples[p95_idx.saturating_sub(1).min(samples.len() - 1)];
        (median, p95)
    }

    let catalog = catalog();
    for count in [10usize, 100, 1000] {
        let temp = temp_store();
        let last_id = seed_synthetic_runs(&temp.store, &catalog, count);

        let mut disk_ms = Vec::new();
        let mut owned_ms = Vec::new();
        let mut overview_ms = Vec::new();
        let mut report_ms = Vec::new();

        for _ in 0..9 {
            let t0 = Instant::now();
            let runs = temp.store.runs().unwrap();
            disk_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

            let t1 = Instant::now();
            let own = owned(&runs, &catalog);
            owned_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
            assert!(!own.is_empty());

            let t2 = Instant::now();
            let ov = overview(&temp.store, &catalog).unwrap();
            overview_ms.push(t2.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(ov.runs.len(), count);

            let t3 = Instant::now();
            let rep = report(&temp.store, &catalog, &last_id).unwrap().unwrap();
            report_ms.push(t3.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(rep.run.id, last_id);
        }

        let (d_med, d_p95) = stats(disk_ms);
        let (o_med, o_p95) = stats(owned_ms);
        let (ov_med, ov_p95) = stats(overview_ms);
        let (r_med, r_p95) = stats(report_ms);
        println!(
            "runs={count:4} | store.runs med={d_med:6.2}ms p95={d_p95:6.2}ms | owned med={o_med:5.2}ms p95={o_p95:5.2}ms | overview med={ov_med:6.2}ms p95={ov_p95:6.2}ms | report med={r_med:6.2}ms p95={r_p95:6.2}ms"
        );
    }
}

/// 05 §5.3: a run from before a tweak was retired can still be undone, and the
/// retired tweak is never planned again.
#[test]
fn a_retired_tweak_can_be_undone_but_is_never_planned() {
    let retired = [
        "background.delivery-optimization.no-peering",
        "background.diagnostic-data.required",
        "security.cpu-mitigations.off",
    ];
    let names = [
        "DODownloadMode",
        "AllowTelemetry",
        "FeatureSettingsOverride",
        "FeatureSettingsOverrideMask",
    ];
    let temp = temp_store();
    let embedded = Catalog::embedded().unwrap();
    // The same three tweaks as they were while they could still be planned.
    let before = Catalog {
        version: embedded.version - 1,
        tweaks: embedded
            .tweaks
            .iter()
            .filter(|t| retired.contains(&t.id.as_str()))
            .cloned()
            .map(|mut t| {
                t.lifecycle = Lifecycle::Active;
                t
            })
            .collect(),
    };
    let mut fake = Fake::default();
    fake.values
        .insert("AllowTelemetry".into(), OpValue::Dword(3));
    let run = run_plan(&temp, &before, &mut fake, PlanKind::AllIn, &[]).unwrap();
    assert_eq!(run.items.len(), retired.len());
    assert_eq!(fake.value("AllowTelemetry"), OpValue::Dword(1));

    let all = owned(&temp.store.runs().unwrap(), &embedded);
    assert_eq!(all[&run.id].undoable.len(), retired.len());
    assert!(all[&run.id].irreversible.is_empty());

    // One on its own: restored, and not put on the deselected list.
    let only = [retired[0].to_owned()];
    let report = undo(
        &temp.store,
        &embedded,
        &mut fake,
        &run.id,
        Some(&only),
        false,
    )
    .unwrap();
    assert_eq!(report.items[0].status, UndoStatus::Restored);
    assert!(temp.store.preferences().unwrap().excluded.is_empty());

    let report = undo_all(&temp.store, &embedded, &mut fake).unwrap();
    assert_eq!(report.items.len(), 2);
    assert_eq!(report.reboot, Reboot::Required);
    assert_eq!(fake.value("AllowTelemetry"), OpValue::Dword(3));
    for name in names.iter().filter(|n| **n != "AllowTelemetry") {
        assert_eq!(fake.value(name), OpValue::Absent, "{name}");
    }

    // Even a state for them in a scan does not bring them into a plan.
    let mut current = scan(&before, &mut fake);
    current.catalog_version = embedded.version;
    let plans = planner::build_plans(&current, &embedded, &temp.store.preferences().unwrap());
    for plan in [&plans.optimized, &plans.all_in] {
        for id in retired {
            assert!(plan.items.iter().all(|i| i.tweak != id), "{id} planned");
            assert!(plan.skipped.iter().all(|s| s.tweak != id), "{id} listed");
        }
    }
}
