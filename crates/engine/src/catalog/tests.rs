//! The catalogue rules (09 fase 3): the embedded catalogue keeps them, and
//! each rule fails on a tweak made to break it.

#![allow(clippy::unwrap_used, reason = "tests")]

use super::ops::{Hive, OpRead, RefreshRate, RegData, ServiceStartup};
use super::*;
use crate::profile::Probe;

/// A tweak that keeps every rule; each test changes one thing.
struct T {
    id: &'static str,
    tier: &'static str,
    costs: &'static str,
    evidence: &'static str,
    test: Option<String>,
    lifecycle: &'static str,
    sources: &'static str,
    extra: String,
    ops: String,
}

fn registry(key: &str, name: &str) -> String {
    format!(
        "[[tweak.op]]\ntype = \"registry_value\"\nhive = \"machine\"\nkey = '{key}'\nname = \"{name}\"\nvalue = {{ dword = 0 }}\n"
    )
}

fn t(id: &'static str) -> T {
    T {
        id,
        tier: "allin",
        costs: "[]",
        evidence: "A",
        test: None,
        lifecycle: "active",
        sources: r#"["https://learn.microsoft.com/example"]"#,
        extra: String::new(),
        ops: registry(r"SOFTWARE\OSSI Test", id),
    }
}

impl T {
    fn toml(&self) -> String {
        let test = self
            .test
            .as_ref()
            .map(|t| format!("test = \"{t}\"\n"))
            .unwrap_or_default();
        format!(
            "[[tweak]]\nid = \"{}\"\ntier = \"{}\"\ngroup = \"performance\"\ncosts = {}\nevidence = \"{}\"\n{test}effect = \"documented\"\nreboot = \"none\"\nlifecycle = \"{}\"\nsources = {}\n{}\n{}\n",
            self.id, self.tier, self.costs, self.evidence, self.lifecycle, self.sources, self.extra, self.ops
        )
    }
}

fn check_with(tweaks: &[T], released: &Released, build: Build) -> Vec<Rule> {
    let text: String = tweaks.iter().map(T::toml).collect();
    match Catalog::parse(&[("background", &text)]) {
        Err(errors) => errors.into_iter().map(|e| e.rule).collect(),
        Ok(catalog) => match validate(&catalog, released, build) {
            Ok(()) => Vec::new(),
            Err(errors) => errors.into_iter().map(|e| e.rule).collect(),
        },
    }
}

fn check(tweaks: &[T]) -> Vec<Rule> {
    check_with(tweaks, &Released::default(), Build::Development)
}

#[test]
fn the_embedded_catalogue_keeps_every_rule() {
    let catalog = Catalog::embedded().unwrap_or_else(|errors| {
        panic!(
            "{}",
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    assert_eq!(catalog.version, VERSION);
    // Every tweak locked in fase 6 (03 §4 and §5; the rejected ones are in
    // 03 §6).
    for id in [
        "power.mode.best-performance",
        "power.plan.performance",
        "gaming.game-mode.on",
        "gaming.windowed-optimizations.on",
        "gaming.hags.on",
        "gaming.background-recording.off",
        "background.edge.startup-boost.off",
        "background.edge.background-mode.off",
        "background.widgets.off",
        "background.startup-apps",
        "background.store-apps.off",
        "background.defender-scan.low-priority",
        "network.eee.off",
        "network.interrupt-moderation.off",
        "security.memory-integrity.off",
        "security.vmp.off",
        "security.bitlocker.off",
        "security.defender-realtime.off",
        "apps.remove.clipchamp",
        "apps.remove.copilot",
        "apps.remove.m365-copilot",
        "apps.remove.feedback-hub",
        "apps.remove.news",
        "apps.remove.solitaire",
        "apps.remove.teams",
        "apps.remove.todo",
        "apps.remove.weather",
        "apps.remove.outlook",
        "apps.remove.quick-assist",
        "apps.remove.sticky-notes",
        "ui.visual-effects.best-performance",
        "storage.trim.on",
        "storage.optimize-schedule.on",
        "comfort.uac.no-prompt",
        "comfort.mouse-acceleration.off",
    ] {
        assert!(catalog.get(id).is_some(), "{id} is missing");
    }
    // Added in the 2026-12-13 review (03 §4.0, plan/research).
    for id in [
        "display.refresh-rate.max",
        "background.search-indexing.off",
        "security.device-encryption.prevent",
        "storage.last-access.off",
        // Plan 16 §8, B62.
        "comfort.storage-sense.on",
        "comfort.hibernation.off",
        "privacy.advertising-id.off",
        "privacy.diagnostic-data.required",
        "privacy.activity-history.off",
        "privacy.suggestions.off",
        "privacy.typing-data.off",
        "privacy.telemetry-tasks.off",
        "privacy.web-search.off",
        "privacy.online-speech.off",
        "privacy.error-reporting.off",
        "privacy.recall.off",
        "privacy.telemetry-service.off",
        "comfort.accessibility-shortcuts.off",
        "comfort.menu-delay.short",
        "apps.remove.bing-search",
        "apps.remove.dev-home",
        "apps.remove.family",
        "apps.remove.movies-tv",
        "apps.remove.phone-link",
        "apps.remove.power-automate",
    ] {
        assert!(catalog.get(id).is_some(), "{id} is missing");
    }
    assert_eq!(catalog.plannable().count(), 66);
    // Retired, kept so that old runs can be undone (05 §5.3).
    for id in [
        "background.delivery-optimization.no-peering",
        "background.diagnostic-data.required",
        "security.cpu-mitigations.off",
    ] {
        let lifecycle = catalog.get(id).map(|t| t.lifecycle);
        assert_eq!(lifecycle, Some(Lifecycle::Retired), "{id}");
    }
    assert_eq!(catalog.tweaks.len(), 69);
    // B47: privacy is its own group, in its own area, and nothing else is.
    for tweak in &catalog.tweaks {
        assert_eq!(
            tweak.area == "privacy",
            tweak.group == Group::Privacy,
            "{} mixes the privacy area and group",
            tweak.id
        );
    }
    assert!(catalog
        .plannable()
        .all(|t| t.lifecycle == Lifecycle::Active));
    // 09 fase 6 DoD: a release build keeps every rule.
    assert!(validate(&catalog, &Released::default(), Build::Release).is_ok());
}

#[test]
fn the_catalogue_is_in_area_then_id_order() {
    let catalog = Catalog::embedded().unwrap();
    let keys: Vec<(usize, &str)> = catalog
        .tweaks
        .iter()
        .map(|t| (area_rank(&t.area), t.id.as_str()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
}

#[test]
fn a_valid_tweak_passes() {
    assert_eq!(check(&[t("background.ok")]), vec![]);
}

#[test]
fn unknown_operation_type_fails() {
    let mut bad = t("background.bad");
    bad.ops = "[[tweak.op]]\ntype = \"registry_clean\"\n".into();
    assert_eq!(check(&[bad]), vec![Rule::Parse]);
}

#[test]
fn unknown_key_in_a_tweak_fails() {
    let mut bad = t("background.bad");
    bad.extra = "priority = 1".into();
    assert_eq!(check(&[bad]), vec![Rule::Parse]);
}

#[test]
fn a_condition_over_a_missing_field_fails() {
    let mut bad = t("background.bad");
    bad.extra = "applies_when = \"cpu.turbo_boost\"".into();
    assert_eq!(check(&[bad]), vec![Rule::UnknownField]);
    let mut bad = t("background.bad");
    bad.extra = "applies_when = 'any(network, keywords has \"*EEE\" and cpu.hybrid)'".into();
    assert_eq!(check(&[bad]), vec![Rule::UnknownField]);
}

#[test]
fn an_effect_check_needs_a_restart() {
    let mut bad = t("background.bad");
    bad.extra = "effective_when = \"not security.memory_integrity_running\"".into();
    assert_eq!(check(&[bad]), vec![Rule::EffectWithoutRestart]);
    let mut bad = t("background.bad");
    bad.extra = "effective_when = \"cpu.turbo_boost\"".into();
    assert_eq!(check(&[bad]), vec![Rule::UnknownField]);
}

#[test]
fn a_tweak_without_a_source_fails() {
    let mut bad = t("background.bad");
    bad.sources = "[]";
    assert_eq!(check(&[bad]), vec![Rule::MissingSource]);
    let mut bad = t("background.bad");
    bad.sources = r#"["http://example.com"]"#;
    assert_eq!(check(&[bad]), vec![Rule::MissingSource]);
}

#[test]
fn level_b_needs_our_own_test_once_it_is_not_a_candidate() {
    let mut bad = t("background.bad");
    bad.evidence = "B";
    assert_eq!(check(&[bad]), vec![Rule::UntestedB]);

    let mut candidate = t("background.candidate");
    candidate.evidence = "B";
    candidate.lifecycle = "candidate";
    assert_eq!(check(&[candidate]), vec![]);

    let mut tested = t("background.tested");
    tested.evidence = "B";
    tested.test = Some("plan/research/background.tested.md".into());
    assert_eq!(check(&[tested]), vec![]);

    let mut wrong = t("background.wrong");
    wrong.evidence = "B";
    wrong.test = Some("plan/research/other.md".into());
    assert!(check(&[wrong]).contains(&Rule::UntestedB));
}

#[test]
fn optimized_may_not_cost_security_features_stability_or_undo() {
    for cost in ["security", "feature", "stability", "irreversible"] {
        let mut bad = t("background.bad");
        bad.tier = "optimized";
        bad.costs = Box::leak(format!("[\"{cost}\"]").into_boxed_str());
        assert!(check(&[bad]).contains(&Rule::OptimizedCost), "{cost}");
    }
    let mut power = t("background.power");
    power.tier = "optimized";
    power.costs = r#"["power"]"#;
    assert_eq!(check(&[power]), vec![]);
}

#[test]
fn two_tweaks_writing_the_same_place_fail_unless_one_replaces_the_other() {
    let mut a = t("background.a");
    let mut b = t("background.b");
    a.ops = registry(r"SOFTWARE\Policies\Shared", "Value");
    b.ops = registry(r"software\policies\shared", "value");
    assert_eq!(check(&[a, b]), vec![Rule::Conflict]);

    let mut a = t("background.a");
    let mut b = t("background.b");
    a.ops = registry(r"SOFTWARE\Policies\Shared", "Value");
    b.ops = registry(r"SOFTWARE\Policies\Shared", "Value");
    b.extra = "replaces = [\"background.a\"]".into();
    assert_eq!(check(&[a, b]), vec![]);

    let mut whole = t("background.whole");
    let mut field = t("background.field");
    whole.ops = registry(r"Software\DX", "Settings");
    field.ops = "[[tweak.op]]\ntype = \"registry_string_field\"\nhive = \"machine\"\nkey = 'Software\\DX'\nname = \"Settings\"\nfield = \"A\"\nvalue = \"1\"\n".into();
    assert_eq!(check(&[whole, field]), vec![Rule::Conflict]);
}

#[test]
fn touching_webview2_or_edge_updates_fails() {
    for key in [
        r"SOFTWARE\Policies\Microsoft\EdgeUpdate",
        r"SOFTWARE\Policies\Microsoft\Edge\WebView2",
        r"SYSTEM\CurrentControlSet\Services\edgeupdatem",
    ] {
        let mut bad = t("background.bad");
        bad.ops = registry(key, "Start");
        assert_eq!(check(&[bad]), vec![Rule::Protected], "{key}");
    }
    let mut task = t("background.bad");
    task.ops = "[[tweak.op]]\ntype = \"scheduled_task\"\npath = '\\MicrosoftEdgeUpdateTaskMachineCore'\nenabled = false\n".into();
    assert_eq!(check(&[task]), vec![Rule::Protected]);
}

#[test]
fn touching_windows_update_fails() {
    for key in [
        r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU",
        r"SYSTEM\CurrentControlSet\Services\wuauserv",
        r"SYSTEM\CurrentControlSet\Services\UsoSvc",
    ] {
        let mut bad = t("background.bad");
        bad.ops = registry(key, "Start");
        assert_eq!(check(&[bad]), vec![Rule::WindowsUpdate], "{key}");
    }
    let mut task = t("background.bad");
    task.ops = "[[tweak.op]]\ntype = \"scheduled_task\"\npath = '\\Microsoft\\Windows\\UpdateOrchestrator\\Schedule Scan'\nenabled = false\n".into();
    assert_eq!(check(&[task]), vec![Rule::WindowsUpdate]);
}

fn service(name: &str) -> String {
    format!("[[tweak.op]]\ntype = \"service\"\nname = \"{name}\"\nstartup = \"disabled\"\n")
}

#[test]
fn turning_off_a_protected_service_fails() {
    for name in ["wuauserv", "UsoSvc", "BITS", "DoSvc", "WaaSMedicSvc"] {
        let mut bad = t("background.bad");
        bad.ops = service(name);
        assert_eq!(check(&[bad]), vec![Rule::WindowsUpdate], "{name}");
    }
    for name in [
        "edgeupdate",
        "WinDefend",
        "WdNisSvc",
        "SecurityHealthService",
    ] {
        let mut bad = t("background.bad");
        bad.ops = service(name);
        assert_eq!(check(&[bad]), vec![Rule::Protected], "{name}");
    }
    let mut fine = t("background.fine");
    fine.ops = service("WSearch");
    assert_eq!(check(&[fine]), vec![]);
}

#[test]
fn a_change_is_only_offered_from_the_values_it_names() {
    let text = "[[tweak.op]]\ntype = \"registry_value\"\nhive = \"user\"\nkey = 'Control Panel\\Desktop'\nname = \"MenuShowDelay\"\nvalue = { string = \"100\" }\nfrom = [{ string = \"400\" }]\n";
    let mut tweak = t("comfort.menu");
    tweak.ops = text.into();
    let catalog = Catalog::parse(&[("comfort", &tweak.toml())]).unwrap();
    let op = &catalog.tweaks[0].ops[0];
    let read = |current: OpValue| OpRead {
        target: Target::Registry {
            hive: Hive::User,
            key: r"Control Panel\Desktop".into(),
            name: "MenuShowDelay".into(),
        },
        current,
        default: None,
    };
    // Windows' default is offered, and the wanted value still reads back.
    assert!(op.offered(&read(OpValue::String("400".into()))));
    assert!(op.offered(&read(OpValue::String("100".into()))));
    // The user's own choice and a missing value are left alone.
    assert!(!op.offered(&read(OpValue::String("20".into()))));
    assert!(!op.offered(&read(OpValue::Absent)));
    // Without `from`, everything is offered, and the JSON is unchanged.
    let plain = Operation::RegistryValue {
        hive: Hive::User,
        key: "K".into(),
        name: "N".into(),
        value: RegData::Dword(1),
        default: None,
        accept: Vec::new(),
        from: Vec::new(),
    };
    assert!(plain.offered(&read(OpValue::Absent)));
    assert!(!serde_json::to_string(&plain).unwrap().contains("from"));
}

#[test]
fn the_new_operation_types_know_their_places() {
    let service = Operation::Service {
        name: "WSearch".into(),
        startup: ServiceStartup::Disabled,
    };
    assert_eq!(service.desired(), OpValue::Text("disabled".into()));
    assert!(service.owns_target(&Target::Service {
        name: "wsearch".into()
    }));
    assert!(!service.owns_target(&Target::Service {
        name: "DiagTrack".into()
    }));
    let display = Operation::DisplayMode {
        refresh: RefreshRate::Highest,
    };
    let target = |device: &str| Target::Display {
        device: device.into(),
        monitor: Probe::Known("Test".into()),
    };
    assert!(display.owns_target(&target(r"\\.\DISPLAY2")));
    // 05 §11: a snapshot cannot point the write at another device.
    assert!(!display.owns_target(&target(r"\\.\PhysicalDrive0")));
    assert!(!display.owns_target(&target(r"\\.\DISPLAY")));
    assert_eq!(
        target(r"\\.\DISPLAY2").place_key(),
        target(r"\\.\display2").place_key()
    );
}

#[test]
fn the_driver_operation_types_know_their_places() {
    use crate::catalog::ops::{NvidiaSetting, RadeonSetting};
    let nvidia = Operation::NvidiaSetting {
        setting: NvidiaSetting::UltraLowLatency,
        value: 1,
    };
    assert_eq!(nvidia.desired(), OpValue::Dword(1));
    assert!(nvidia.owns_target(&Target::NvidiaProfile {
        setting: NvidiaSetting::UltraLowLatency
    }));
    assert!(!nvidia.owns_target(&Target::NvidiaProfile {
        setting: NvidiaSetting::MaxPrerenderedFrames
    }));
    assert_eq!(NvidiaSetting::MaxPrerenderedFrames.id(), 0x007B_A09E);
    let radeon = Operation::RadeonSetting {
        setting: RadeonSetting::AntiLag,
        enabled: true,
    };
    let card = |pnp: &str| Target::RadeonGpu {
        pnp: pnp.into(),
        name: Probe::Known("Radeon".into()),
        setting: RadeonSetting::AntiLag,
    };
    assert!(radeon.owns_target(&card(r"PCI\VEN_1002&DEV_744C&SUBSYS_1&REV_C8\6&2")));
    assert!(radeon.owns_target(&card(r"pci\ven_1002&dev_744c")));
    // 05 §11: a snapshot cannot point the write at another vendor's card.
    assert!(!radeon.owns_target(&card(r"PCI\VEN_10DE&DEV_2786")));
    assert!(!radeon.owns_target(&card(r"ROOT\DISPLAY\0000")));
    let catalog = Catalog::embedded().unwrap();
    let ultra = catalog.get("gaming.nvidia-low-latency.ultra").unwrap();
    assert_eq!(
        ultra.ops.iter().map(Operation::desired).collect::<Vec<_>>(),
        [OpValue::Dword(1), OpValue::Dword(1), OpValue::Dword(2)]
    );
}

#[test]
fn changed_operations_under_a_released_id_fail() {
    let tweak = t("background.released");
    let text = tweak.toml();
    let catalog = Catalog::parse(&[("background", &text)]).unwrap();
    let ops = serde_json::to_value(&catalog.tweaks[0].ops).unwrap();
    let mut released = Released::default();
    released.tweaks.insert("background.released".into(), ops);
    assert_eq!(
        check_with(&[t("background.released")], &released, Build::Development),
        vec![]
    );

    let mut changed = t("background.released");
    changed.ops = registry(r"SOFTWARE\OSSI Test", "Other");
    assert_eq!(
        check_with(&[changed], &released, Build::Development),
        vec![Rule::ChangedOps]
    );
    assert_eq!(
        check_with(&[t("background.new")], &released, Build::Development),
        vec![Rule::RemovedReleased]
    );
}

#[test]
fn a_candidate_fails_a_release_build() {
    let mut candidate = t("background.candidate");
    candidate.lifecycle = "candidate";
    assert_eq!(
        check_with(&[candidate], &Released::default(), Build::Release),
        vec![Rule::Candidate]
    );
}

#[test]
fn operations_that_cannot_be_undone_need_irreversible() {
    let mut bad = t("background.bad");
    bad.ops = "[[tweak.op]]\ntype = \"app_package\"\nfamily = \"Contoso.App_8wekyb3d8bbwe\"\ninstalled = false\n".into();
    assert_eq!(check(&[bad]), vec![Rule::IrreversibleUnmarked]);
}

#[test]
fn values_an_operation_cannot_write_fail() {
    let mut bad = t("background.bad");
    bad.ops = "[[tweak.op]]\ntype = \"startup_entry\"\nenabled = true\n".into();
    assert_eq!(check(&[bad]), vec![Rule::Unsupported]);
}

#[test]
fn ids_must_be_unique_in_their_area_and_relations_must_exist() {
    let mut a = t("background.same");
    let mut b = t("background.same");
    a.ops = registry(r"SOFTWARE\A", "A");
    b.ops = registry(r"SOFTWARE\B", "B");
    assert_eq!(check(&[a, b]), vec![Rule::DuplicateId]);
    assert_eq!(check(&[t("power.misplaced")]), vec![Rule::BadId]);
    assert_eq!(check(&[t("background.Upper")]), vec![Rule::BadId]);
    let mut bad = t("background.bad");
    bad.extra = "requires = [\"background.missing\"]".into();
    assert_eq!(check(&[bad]), vec![Rule::UnknownRelation]);
}

#[test]
fn a_tweak_needs_an_operation() {
    let mut bad = t("background.bad");
    bad.ops = String::new();
    assert_eq!(check(&[bad]), vec![Rule::NoOperations]);
}

#[test]
fn our_power_plan_counts_only_with_windows_own_values() {
    let catalog = Catalog::embedded().unwrap();
    let op = &catalog.get("power.plan.performance").unwrap().ops[0];
    let Operation::PowerScheme { scheme, .. } = op else {
        panic!("power.plan.performance is not a power plan");
    };
    let read = |current| OpRead {
        target: Target::ActivePowerScheme,
        current,
        default: None,
    };
    assert!(op.matches(&read(OpValue::Guid(scheme.clone()))));
    assert!(!op.matches(&read(OpValue::ChangedScheme(scheme.clone()))));
    assert!(!op.matches(&read(OpValue::Guid(
        "381b4222-f694-41f0-9685-ff5bb260df2e".into()
    ))));
}

/// Prints every tweak's operations in the form `catalog/released.json`
/// keeps them (05 §5.3). Run after a release and paste the tweaks that
/// shipped:
/// `cargo test -p ossi-engine --lib print_the_release_fingerprint -- --ignored --nocapture`
#[test]
#[ignore = "a tool, not a check"]
fn print_the_release_fingerprint() {
    let catalog = Catalog::embedded().unwrap();
    let tweaks: std::collections::BTreeMap<&str, serde_json::Value> = catalog
        .tweaks
        .iter()
        .map(|t| (t.id.as_str(), serde_json::to_value(&t.ops).unwrap()))
        .collect();
    println!("FINGERPRINT {}", serde_json::to_string(&tweaks).unwrap());
}
