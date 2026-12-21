//! Cross-language benchmark workload for the pure hot paths of the engine:
//! condition parsing and evaluation (`catalog/condition.rs`) and JSON
//! parse/stringify (`store.rs`). The same workload runs in Node.js, Bun, Go
//! and Python; see `benchmarks/README.md`.
//!
//! Run: `cargo run --release -p ossi-engine --example crosslang_bench -- \
//!   --workload <workload.json> --payload <payload.json>`

use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use ossi_engine::catalog::{Catalog, Condition, Context, Truth};
use ossi_engine::planner::{self, Preferences};
use ossi_engine::profile::SystemProfile;
use ossi_engine::run::Run;
use ossi_engine::scan::ScanResult;
use ossi_engine::state::{TweakState, TweakStatus};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Workload {
    conditions: Vec<String>,
    profile: SystemProfile,
}

struct Args {
    workload: PathBuf,
    payload: PathBuf,
    parse_iters: u32,
    eval_iters: u32,
    json_iters: u32,
    repeats: u32,
}

fn parse_args() -> Result<Args, String> {
    let mut workload = None;
    let mut payload = None;
    let (mut parse_iters, mut eval_iters, mut json_iters, mut repeats) =
        (150u32, 1500u32, 30u32, 5u32);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |name: &str| -> Result<u32, String> {
            args.next()
                .ok_or_else(|| format!("{name} needs a value"))?
                .parse::<u32>()
                .map_err(|error| format!("{name}: {error}"))
        };
        match arg.as_str() {
            "--workload" => workload = args.next().map(PathBuf::from),
            "--payload" => payload = args.next().map(PathBuf::from),
            "--parse-iters" => parse_iters = number("--parse-iters")?,
            "--eval-iters" => eval_iters = number("--eval-iters")?,
            "--json-iters" => json_iters = number("--json-iters")?,
            "--repeats" => repeats = number("--repeats")?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        workload: workload.ok_or("--workload is required")?,
        payload: payload.ok_or("--payload is required")?,
        parse_iters,
        eval_iters,
        json_iters,
        repeats: repeats.max(1),
    })
}

fn truth_code(truth: Truth) -> u32 {
    match truth {
        Truth::True => 1,
        Truth::False => 0,
        Truth::Unknown(_) => 2,
    }
}

type BoxError = Box<dyn std::error::Error>;

/// One warm-up round to fill caches, then `repeats` timed rounds.
fn timed(
    repeats: u32,
    mut work: impl FnMut() -> Result<u32, BoxError>,
) -> Result<(Vec<f64>, u32), BoxError> {
    let mut checksum = work()?;
    let mut times = Vec::with_capacity(repeats as usize);
    for _ in 0..repeats {
        let started = Instant::now();
        checksum = work()?;
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    Ok((times, black_box(checksum)))
}

fn mix(hash: &mut u32, byte: u8) {
    *hash = (*hash ^ u32::from(byte)).wrapping_mul(16_777_619);
}

fn walk(value: &Value, hash: &mut u32) {
    match value {
        Value::Null => mix(hash, 0),
        Value::Bool(true) => mix(hash, 1),
        Value::Bool(false) => mix(hash, 2),
        Value::Number(number) => {
            mix(hash, 3);
            for byte in number.as_f64().unwrap_or(0.0).to_bits().to_le_bytes() {
                mix(hash, byte);
            }
        }
        Value::String(text) => {
            mix(hash, 4);
            for &byte in text.as_bytes() {
                mix(hash, byte);
            }
        }
        Value::Array(items) => {
            mix(hash, 5);
            for item in items {
                walk(item, hash);
            }
            mix(hash, 6);
        }
        Value::Object(map) => {
            mix(hash, 7);
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            for key in keys {
                for &byte in key.as_bytes() {
                    mix(hash, byte);
                }
                if let Some(inner) = map.get(key) {
                    walk(inner, hash);
                }
            }
            mix(hash, 8);
        }
    }
}

fn json_checksum(value: &Value) -> u32 {
    let mut hash = 2_166_136_261u32;
    walk(value, &mut hash);
    hash
}

fn run() -> Result<(), BoxError> {
    let args = parse_args().map_err(|error| -> BoxError { error.into() })?;
    let workload: Workload = serde_json::from_str(&fs::read_to_string(&args.workload)?)?;
    let payload_text = fs::read_to_string(&args.payload)?;

    // Parse once for the checksum case; every parse round repeats this work.
    let parsed: Vec<Condition> = workload
        .conditions
        .iter()
        .map(|source| Condition::parse(source))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| -> BoxError { Box::new(error) })?;
    let parsed_count = parsed.len() as u32;

    let context = Context::new(&workload.profile);

    let parse_conditions = workload.conditions.clone();
    let parse_times = timed(args.repeats, move || {
        let mut total = 0u32;
        for _ in 0..args.parse_iters {
            let parsed = parse_conditions
                .iter()
                .map(|source| Condition::parse(source))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| -> BoxError { Box::new(error) })?;
            total = total.wrapping_add(black_box(parsed.len() as u32));
        }
        Ok(total)
    })?;

    let (eval_times, eval_checksum) = timed(args.repeats, || {
        let mut acc = 0u32;
        for _ in 0..args.eval_iters {
            for condition in &parsed {
                let code = truth_code(black_box(condition.eval(&context)));
                acc = acc.wrapping_mul(31).wrapping_add(code);
            }
        }
        Ok(acc)
    })?;

    // The real store path: typed `Run` through serde_json, as `store.rs` does.
    let (json_times, _) = timed(args.repeats, || {
        let mut total = 0u32;
        for _ in 0..args.json_iters {
            let run: Run = serde_json::from_str(&payload_text)?;
            let bytes = serde_json::to_vec(&run)?;
            total = total.wrapping_add(black_box(bytes.len() as u32));
        }
        Ok(total)
    })?;
    let payload_value: Value = serde_json::from_str(&payload_text)?;
    let json_hash = json_checksum(&payload_value);

    // Engine-only cases: catalogue load and plan build from a fixed scan
    // shape, so the planner cost can be followed over time.
    let catalog = Catalog::embedded()
        .map_err(|errors| format!("catalogue did not build: {} errors", errors.len()))?;
    let catalog_tweaks = catalog.tweaks.len();
    let catalog_conditions = catalog
        .tweaks
        .iter()
        .map(|tweak| {
            usize::from(tweak.applies_when.is_some())
                + usize::from(tweak.blocked_when.is_some())
                + usize::from(tweak.effective_when.is_some())
        })
        .sum::<usize>();
    let (catalog_times, _) = timed(args.repeats, || {
        let mut total = 0u32;
        for _ in 0..20 {
            let catalog = Catalog::embedded()
                .map_err(|errors| format!("catalogue did not build: {} errors", errors.len()))?;
            total = total.wrapping_add(catalog.tweaks.len() as u32);
        }
        Ok(total)
    })?;
    let catalog_per_load: Vec<f64> = catalog_times.iter().map(|ms| ms / 20.0).collect();
    let states: Vec<TweakStatus> = catalog
        .plannable()
        .map(|tweak| TweakStatus {
            tweak: tweak.id.clone(),
            state: TweakState::NotApplied,
            ops: Vec::new(),
        })
        .collect();
    let scan = ScanResult {
        scan_id: "benchmark".to_owned(),
        catalog_version: catalog.version,
        duration_ms: 0,
        profile: workload.profile.clone(),
        states,
    };
    let preferences = Preferences::default();
    let (plan_times, _) = timed(args.repeats, || {
        let mut total = 0u32;
        for _ in 0..50 {
            let plans = planner::build_plans(&scan, &catalog, &preferences);
            total = total
                .wrapping_add(plans.optimized.items.len() as u32)
                .wrapping_add(plans.all_in.items.len() as u32);
        }
        Ok(total)
    })?;
    let plan_per_build: Vec<f64> = plan_times.iter().map(|ms| ms / 50.0).collect();

    let result = json!({
        "language": "rust",
        "runtime": "rust (ossi-engine release)",
        "checksums": {
            "parsed": parsed_count,
            "eval": eval_checksum,
            "json": json_hash,
        },
        "times_ms": {
            "condition_parse": parse_times.0,
            "condition_eval": eval_times,
            "json_roundtrip": json_times,
        },
        "engine": {
            "catalog_tweaks": catalog_tweaks,
            "catalog_conditions": catalog_conditions,
            "catalog_load_ms": catalog_per_load,
            "plan_build_ms": plan_per_build,
        },
    });
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("crosslang_bench: {error}");
        std::process::exit(1);
    }
}
