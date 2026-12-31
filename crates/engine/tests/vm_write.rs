//! Writes against a test key (05 §14, first row): read, write, verify and
//! restore, including `Absent` → written → `Absent` with the keys the write
//! created. These write to Windows, so they only run in the test VM (09
//! fase 4, B41): elevated, with `OSSI_VM=1`, and with `--ignored`:
//!
//! ```text
//! set OSSI_VM=1
//! cargo test -p ossi-engine --test vm_write -- --ignored --test-threads=1
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use ossi_engine::apply::OpSystem;
use ossi_engine::catalog::{Catalog, OpValue, Operation};
use ossi_engine::ops::{OpReader, SystemOps};
use ossi_engine::run::OpSnapshot;
use ossi_engine::ComScope;

const KEY: &str = r"SOFTWARE\OSSI Optimizer Test\Inner";

fn in_vm() -> bool {
    std::env::var("OSSI_VM").as_deref() == Ok("1")
}

fn ops() -> Vec<Operation> {
    let text = format!(
        r#"
[[tweak]]
id = "test.vm"
tier = "optimized"
group = "performance"
costs = []
evidence = "A"
effect = "documented"
reboot = "none"
lifecycle = "candidate"
sources = ["https://learn.microsoft.com/"]

[[tweak.op]]
type = "registry_value"
hive = "machine"
key = '{KEY}'
name = "Value"
value = {{ dword = 1 }}

[[tweak.op]]
type = "registry_string_field"
hive = "user"
key = '{KEY}'
name = "Fields"
field = "Wanted"
value = "1"
"#
    );
    let catalog = Catalog::parse(&[("gaming", &text)]).unwrap();
    catalog.get("test.vm").unwrap().ops.clone()
}

/// Write, verify by reading back, restore, verify the original is back.
fn round_trip(sys: &mut SystemOps<'_>, op: &Operation) {
    let read = sys.read(op).unwrap().remove(0);
    let (before, created) = sys.snapshot(op, &read.target).unwrap();
    assert_eq!(before, OpValue::Absent, "start from a clean VM checkpoint");
    assert!(!created.is_empty(), "the test key should not exist yet");
    sys.write(op, &read.target).unwrap();
    let after = sys.read(op).unwrap().remove(0);
    assert!(op.matches(&after), "read back {after:?}");
    let snapshot = OpSnapshot {
        op: 0,
        kind: op.kind().into(),
        target: read.target.clone(),
        before: before.clone(),
        written: op.desired(),
        created,
    };
    assert_eq!(sys.restore(op, &snapshot).unwrap(), None);
    let (now, created_again) = sys.snapshot(op, &read.target).unwrap();
    assert!(op.restored(&before, &now), "restored to {now:?}");
    assert!(!created_again.is_empty(), "the created keys are gone again");
}

#[test]
#[ignore = "writes to Windows; only in the test VM"]
fn registry_operations_round_trip_against_the_test_key() {
    if !in_vm() {
        eprintln!("skipped: set OSSI_VM=1 in the test VM");
        return;
    }
    let _com = ComScope::enter();
    let catalog = Catalog::embedded().unwrap();
    let scan = ossi_engine::scan::scan(&catalog, |_| {}).unwrap();
    let mut sys = SystemOps::new(&scan.profile);
    sys.ensure_writable().expect("run elevated");
    for op in ops() {
        round_trip(&mut sys, &op);
    }
}

/// One test-only tweak around a single operation, so a round trip does not
/// depend on whether the planner would offer it on this machine.
fn single(op: &str) -> Operation {
    let text = format!(
        r#"
[[tweak]]
id = "test.vm.single"
tier = "optimized"
group = "performance"
costs = []
evidence = "A"
effect = "documented"
reboot = "none"
lifecycle = "candidate"
sources = ["https://learn.microsoft.com/"]

[[tweak.op]]
{op}
"#
    );
    let catalog = Catalog::parse(&[("gaming", &text)]).unwrap();
    catalog.get("test.vm.single").unwrap().ops[0].clone()
}

/// Write, read back, restore and read again for every place the operation
/// reads, timing each step (05 §14, every operation type).
fn round_trip_any(sys: &mut SystemOps<'_>, label: &str, op: &Operation) {
    let reads = sys.read(op).unwrap();
    assert!(
        !reads.is_empty(),
        "{label}: nothing to write on this machine"
    );
    for read in reads {
        assert!(!op.matches(&read), "{label}: already as wanted, {read:?}");
        let (before, created) = sys.snapshot(op, &read.target).unwrap();
        let started = std::time::Instant::now();
        sys.write(op, &read.target).unwrap();
        let wrote = started.elapsed();
        let after = sys
            .read(op)
            .unwrap()
            .into_iter()
            .find(|r| r.target == read.target)
            .unwrap();
        assert!(op.matches(&after), "{label}: read back {after:?}");
        let snapshot = OpSnapshot {
            op: 0,
            kind: op.kind().into(),
            target: read.target.clone(),
            before: before.clone(),
            written: op.desired(),
            created,
        };
        let started = std::time::Instant::now();
        let fallback = sys.restore(op, &snapshot).unwrap();
        let restored_in = started.elapsed();
        let (now, _) = sys.snapshot(op, &read.target).unwrap();
        assert!(op.restored(&before, &now), "{label}: restored to {now:?}");
        eprintln!(
            "{label}: {:?} -> {:?} -> {now:?}; write {wrote:?}, restore {restored_in:?}, fallback {fallback:?}",
            read.current, after.current
        );
    }
}

#[test]
#[ignore = "writes to Windows; only in the test VM"]
fn every_other_operation_type_round_trips() {
    if !in_vm() {
        eprintln!("skipped: set OSSI_VM=1 in the test VM");
        return;
    }
    let _com = ComScope::enter();
    let catalog = Catalog::embedded().unwrap();
    let scan = ossi_engine::scan::scan(&catalog, |_| {}).unwrap();
    let mut sys = SystemOps::new(&scan.profile);
    sys.ensure_writable().expect("run elevated");
    let mut ops = vec![
        (
            "power_mode",
            single("type = \"power_mode\"\nsource = \"ac\"\nmode = \"best_performance\""),
        ),
        (
            "power_scheme",
            catalog.get("power.plan.performance").unwrap().ops[0].clone(),
        ),
        (
            "scheduled_task",
            single(
                r#"type = "scheduled_task"
path = '\Microsoft\Windows\Defrag\ScheduledDefrag'
enabled = false"#,
            ),
        ),
        (
            "optional_feature",
            single("type = \"optional_feature\"\nname = \"TelnetClient\"\nenabled = true"),
        ),
        // 03b §8: a new operation type runs through here once before it is
        // released. The VM has one display mode, so `display_mode` shows the
        // read and the snapshot; a real change needs a real display.
        (
            "service",
            single("type = \"service\"\nname = \"WSearch\"\nstartup = \"disabled\""),
        ),
        (
            "display_mode",
            single("type = \"display_mode\"\nrefresh = \"highest\""),
        ),
    ];
    if let Ok(volume) = std::env::var("OSSI_VM_TRIM") {
        ops.push((
            "volume_setting",
            single(&format!(
                "type = \"volume_setting\"\nsetting = \"delete_notify\"\nfilesystem = \"ntfs\"\nenabled = {volume}"
            )),
        ));
    }
    if let (Ok(keyword), Ok(value)) = (
        std::env::var("OSSI_VM_NET_KEYWORD"),
        std::env::var("OSSI_VM_NET_VALUE"),
    ) {
        ops.push((
            "device_setting",
            single(&format!(
                "type = \"device_setting\"\nclass = \"net\"\nkeyword = \"{keyword}\"\nvalue = \"{value}\""
            )),
        ));
    }
    let only = std::env::var("OSSI_VM_ONLY").ok();
    for (label, op) in &ops {
        if only.as_deref().is_some_and(|o| o != *label) {
            continue;
        }
        round_trip_any(&mut sys, label, op);
    }
}

const PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
const IDLE_DISABLE: &str = "5d76a2ca-e8c0-402f-a133-2158492d58ad";
const PCI_EXPRESS: &str = "501a4d13-42af-4429-9fd1-a8218c268e20";
const LINK_STATE: &str = "ee12f906-d277-404b-b6da-e5fa1a576df5";
const SLEEP: &str = "238c9fa8-0aad-41ed-83f4-97be242c8f20";
const SLEEP_AFTER: &str = "29f6c1db-86da-48c5-9fdb-f2b67b1f44da";
const HIGH_PERFORMANCE: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

fn run(program: &str, args: &[&str]) -> String {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{program} {args:?}: {text}");
    text
}

/// The last hexadecimal number on the first line containing `label`.
fn hex_after(text: &str, label: &str) -> u32 {
    let line = text.lines().find(|l| l.contains(label)).unwrap();
    u32::from_str_radix(line.rsplit("0x").next().unwrap().trim(), 16).unwrap()
}

/// What a plan has for a setting, plugged in and on battery.
fn indices(scheme: &str, subgroup: &str, setting: &str) -> (u32, u32) {
    let text = run("powercfg", &["/qh", scheme, subgroup, setting]);
    (
        hex_after(&text, "Current AC Power Setting Index"),
        hex_after(&text, "Current DC Power Setting Index"),
    )
}

fn set_indices(scheme: &str, subgroup: &str, setting: &str, (ac, dc): (u32, u32)) {
    for (flag, value) in [("/setacvalueindex", ac), ("/setdcvalueindex", dc)] {
        run(
            "powercfg",
            &[flag, scheme, subgroup, setting, &value.to_string()],
        );
    }
}

/// Windows' own value for High performance, the one "Restore default
/// settings for this plan" uses.
fn windows_value(subgroup: &str, setting: &str) -> (u32, u32) {
    let key = format!(
        r"HKLM\SYSTEM\CurrentControlSet\Control\Power\PowerSettings\{subgroup}\{setting}\DefaultPowerSchemeValues\{HIGH_PERFORMANCE}"
    );
    let text = run("reg", &["query", &key]);
    (
        hex_after(&text, "ACSettingIndex"),
        hex_after(&text, "DCSettingIndex"),
    )
}

/// 03 §4.1: our plan gets Windows' own processor and PCI Express values even
/// when another program has changed High performance first. Outside the two
/// groups the copy is kept. A change to our plan afterwards counts as not
/// applied until it is written again.
#[test]
#[ignore = "writes to Windows; only in the test VM"]
fn our_power_plan_takes_windows_values_not_what_high_performance_has() {
    if !in_vm() {
        eprintln!("skipped: set OSSI_VM=1 in the test VM");
        return;
    }
    let _com = ComScope::enter();
    let catalog = Catalog::embedded().unwrap();
    let scan = ossi_engine::scan::scan(&catalog, |_| {}).unwrap();
    let mut sys = SystemOps::new(&scan.profile);
    sys.ensure_writable().expect("run elevated");
    let op = catalog.get("power.plan.performance").unwrap().ops[0].clone();
    let Operation::PowerScheme { scheme, .. } = &op else {
        panic!("power.plan.performance is not a power plan");
    };

    // What another program could have left in High performance.
    let touched = [
        (PROCESSOR, IDLE_DISABLE, (1, 1)),
        (PCI_EXPRESS, LINK_STATE, (2, 2)),
        (SLEEP, SLEEP_AFTER, (600, 600)),
    ];
    let saved: Vec<_> = touched
        .iter()
        .map(|(g, s, _)| indices(HIGH_PERFORMANCE, g, s))
        .collect();
    for (g, s, value) in touched {
        set_indices(HIGH_PERFORMANCE, g, s, value);
    }

    let read = sys.read(&op).unwrap().remove(0);
    assert!(!op.matches(&read), "already as wanted: {read:?}");
    let (before, created) = sys.snapshot(&op, &read.target).unwrap();
    assert!(!created.is_empty(), "our plan should not exist yet");
    sys.write(&op, &read.target).unwrap();
    let after = sys.read(&op).unwrap().remove(0);
    assert!(op.matches(&after), "read back {after:?}");
    assert_eq!(indices(scheme, PROCESSOR, IDLE_DISABLE), (0, 0));
    assert_eq!(windows_value(PROCESSOR, IDLE_DISABLE), (0, 0));
    assert_eq!(
        indices(scheme, PCI_EXPRESS, LINK_STATE),
        windows_value(PCI_EXPRESS, LINK_STATE)
    );
    assert_eq!(indices(scheme, SLEEP, SLEEP_AFTER), (600, 600));

    set_indices(scheme, PROCESSOR, IDLE_DISABLE, (1, 1));
    let changed = sys.read(&op).unwrap().remove(0);
    assert_eq!(changed.current, OpValue::ChangedScheme(scheme.clone()));
    assert!(!op.matches(&changed));
    sys.write(&op, &read.target).unwrap();
    assert!(op.matches(&sys.read(&op).unwrap().remove(0)));
    assert_eq!(indices(scheme, PROCESSOR, IDLE_DISABLE), (0, 0));

    let snapshot = OpSnapshot {
        op: 0,
        kind: op.kind().into(),
        target: read.target.clone(),
        before: before.clone(),
        written: op.desired(),
        created,
    };
    assert_eq!(sys.restore(&op, &snapshot).unwrap(), None);
    let (now, _) = sys.snapshot(&op, &read.target).unwrap();
    assert!(op.restored(&before, &now), "restored to {now:?}");
    assert!(
        !run("powercfg", &["/list"])
            .to_ascii_lowercase()
            .contains(scheme.as_str()),
        "our plan is gone"
    );
    for ((g, s, _), value) in touched.iter().zip(saved) {
        set_indices(HIGH_PERFORMANCE, g, s, value);
    }
    eprintln!(
        "power plan: {:?} -> {:?} -> {now:?}",
        read.current, after.current
    );
}

/// The graphics driver tweaks cannot run in the VM: it has no NVIDIA or
/// Radeon driver (03b §8). This runs once on a real machine, with the
/// owner's permission, through the catalogue's own operations: write, read
/// back, undo, read again. Elevated, with `OSSI_GPU_WRITE=1`:
///
/// ```text
/// set OSSI_GPU_WRITE=1
/// cargo test -p ossi-engine --test vm_write gpu_driver -- --ignored --nocapture
/// ```
#[test]
#[ignore = "writes to the graphics driver; only with the owner's permission"]
fn gpu_driver_settings_round_trip() {
    if std::env::var("OSSI_GPU_WRITE").as_deref() != Ok("1") {
        eprintln!("skipped: set OSSI_GPU_WRITE=1");
        return;
    }
    let _com = ComScope::enter();
    let catalog = Catalog::embedded().unwrap();
    let scan = ossi_engine::scan::scan(&catalog, |_| {}).unwrap();
    let mut sys = SystemOps::new(&scan.profile);
    sys.ensure_writable().expect("run elevated");
    let mut tested = 0;
    for id in [
        "gaming.nvidia-low-latency.ultra",
        "gaming.amd-anti-lag.on",
        "gaming.nvidia-smooth-motion.on",
        "gaming.nvidia-resizable-bar.all-games",
        "gaming.gpu-overclock.mild",
    ] {
        for (index, op) in catalog.get(id).unwrap().ops.iter().enumerate() {
            let before: Vec<_> = sys.read(op).unwrap();
            if before.is_empty() {
                eprintln!("{id} op {index}: no driver or card with the setting here");
                continue;
            }
            if before.iter().any(|r| op.matches(r)) {
                eprintln!("{id} op {index}: already as wanted, left alone");
                continue;
            }
            round_trip_any(&mut sys, &format!("{id} op {index}"), op);
            assert_eq!(
                sys.read(op).unwrap(),
                before,
                "{id} op {index}: back as before"
            );
            tested += 1;
        }
    }
    assert!(
        tested > 0,
        "no graphics driver setting could be tested here"
    );
}

/// The Startup tab's switch (plan 15 §9): turn one Run or folder entry and
/// one packaged startup task off and on, the way Settings does, and check
/// that each ends as it was. Needs at least one of each in the VM (Windows
/// Terminal brings a startup task).
#[test]
#[ignore = "writes to Windows; only in the test VM"]
fn startup_app_switches_round_trip() {
    use ossi_engine::autostart::{self, AutostartSource};
    if !in_vm() {
        eprintln!("skipped: set OSSI_VM=1 in the test VM");
        return;
    }
    let _com = ComScope::enter();
    let store = ossi_engine::store::Store::system().unwrap();
    let before = autostart::list().unwrap();
    let mut tested = 0;
    for packaged in [false, true] {
        let Some(entry) = before
            .entries
            .iter()
            .find(|e| !e.by_policy && (e.source == AutostartSource::Packaged) == packaged)
        else {
            eprintln!(
                "no {} startup app here",
                if packaged {
                    "packaged"
                } else {
                    "Run or folder"
                }
            );
            continue;
        };
        let flipped = autostart::set_enabled(&store, &entry.id, !entry.enabled).unwrap();
        assert_eq!(flipped, !entry.enabled, "{}: switched", entry.id);
        let read = autostart::list().unwrap();
        let now = read.entries.iter().find(|e| e.id == entry.id).unwrap();
        assert_eq!(now.enabled, !entry.enabled, "{}: read back", entry.id);
        let back = autostart::set_enabled(&store, &entry.id, entry.enabled).unwrap();
        assert_eq!(back, entry.enabled, "{}: back as before", entry.id);
        tested += 1;
    }
    assert!(tested > 0, "no startup app could be tested here");
    let after = autostart::list().unwrap();
    let states = |l: &autostart::AutostartList| -> Vec<(String, bool)> {
        l.entries
            .iter()
            .map(|e| (e.id.clone(), e.enabled))
            .collect()
    };
    assert_eq!(states(&after), states(&before), "every app as before");
}

/// 16 §11 C2: cleans the safe categories and optimizes the drive. A shader
/// file the engine empties itself goes; a file in use stays. Writes a
/// cleanup record each time.
#[test]
#[ignore = "deletes files; only in the test VM"]
fn cleanup_and_drive_optimization_run() {
    use ossi_engine::cleanup::{self, CleanupOutcome};
    use ossi_engine::measure::Cancel;
    use ossi_engine::store::Store;
    if !in_vm() {
        return;
    }
    let _com = ComScope::enter();
    let store = Store::system().unwrap();
    let scan = cleanup::scan(|_| {}).unwrap();
    assert!(scan.drive.free_bytes.is_some());
    let cache =
        std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(r"NVIDIA\DXCache");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("ossi-test.bin"), vec![1u8; 4096]).unwrap();
    let ids: Vec<String> = scan
        .items
        .iter()
        .filter(|i| i.preselected)
        .map(|i| i.id.clone())
        .chain(["cache.shaders".to_owned()])
        .collect();
    let record = cleanup::run(&store, &ids, &Cancel::new(), |_| {}).unwrap();
    assert_eq!(record.items.len(), ids.len());
    for item in &record.items {
        assert_eq!(item.outcome, CleanupOutcome::Done, "{}", item.id);
    }
    assert!(!cache.join("ossi-test.bin").exists());
    assert!(cache.is_dir(), "the root stays");
    assert!(store.cleanups().unwrap().iter().any(|r| r.id == record.id));

    let optimized = cleanup::optimize(&store).unwrap();
    let result = optimized.optimize.unwrap();
    assert_eq!(result.outcome, CleanupOutcome::Done);
}

/// 17 §8: creates a restore point from the tab, finds it in the list and
/// deletes it again. Within Windows' 24 hours the outcome is `Reused` and
/// nothing is deleted.
#[test]
#[ignore = "writes to Windows; only in the test VM"]
fn restore_point_create_and_delete() {
    use ossi_engine::restore_points;
    use ossi_engine::run::RestoreOutcome;
    if !in_vm() {
        eprintln!("skipped: set OSSI_VM=1 in the test VM");
        return;
    }
    let _com = ComScope::enter();
    let store = ossi_engine::store::Store::system().unwrap();
    let cancel = ossi_engine::measure::Cancel::new();
    let created = restore_points::create(&store, "OSSI Optimizer · VM test", &cancel).unwrap();
    match created.point.outcome {
        RestoreOutcome::Created => {
            let sequence = u32::try_from(created.point.sequence.unwrap()).unwrap();
            let point = created
                .list
                .points
                .iter()
                .find(|p| p.sequence == sequence)
                .unwrap();
            assert!(point.by_ossi, "marked as OSSI's");
            let after = restore_points::delete(&store, sequence, &cancel).unwrap();
            assert!(
                after.points.iter().all(|p| p.sequence != sequence),
                "deleted"
            );
            assert!(matches!(
                restore_points::delete(&store, sequence, &cancel),
                Err(restore_points::RestorePointError::NotFound { .. })
            ));
        }
        RestoreOutcome::Reused => eprintln!("Windows reused a point from the last 24 hours"),
        other => panic!("System Protection must be on in the VM: {other:?}"),
    }
}
