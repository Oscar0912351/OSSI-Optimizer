# Cross-language benchmarks

The same pure workloads, implemented in several languages, so the cost of a
hot path can be compared and followed over time.

| Case | Mirrors | What is timed |
|---|---|---|
| `condition_parse` | `crates/engine/src/catalog/condition.rs` | Tokenise and parse every condition from the real catalogue |
| `condition_eval` | `crates/engine/src/catalog/condition.rs` | Evaluate every parsed condition against the `intel_hybrid` profile |
| `json_roundtrip` | `crates/engine/src/store.rs` | Parse a stored `Run` payload and serialise it compactly |

Languages and runtimes:

- **Rust** uses the real `ossi-engine` types (`Condition::parse`, `Condition::eval`, `Context::new`, `Run` through `serde_json`). It also reports two Rust-only cases: catalogue load (`Catalog::embedded`) and plan build (`planner::build_plans` on a fixed scan with `NotApplied` states). Those two are not in the cross-language comparison.
- **Node.js** and **Bun** run the same JavaScript file (`benchmarks/js/bench.mjs`), so the runtime difference is visible.
- **Go** (`benchmarks/go/main.go`).
- **Python** (`benchmarks/python/bench.py`). If Python is not on `PATH`, set `PYTHON` to the interpreter, for example `PYTHON=C:/path/to/python.exe`.

Every implementation produces the same checksums (parsed count, evaluation
result hash, JSON hash). `run.mjs` stops with an error if one differs, so a
faster number cannot come from doing less work. The JSON payload is a synthetic
`Run` (run.rs) that only exists to exercise parse and serialise; the profile and
conditions are the real test fixture and catalogue.

## Run

```sh
node benchmarks/run.mjs
# or
npm run bench
```

Options: `--repeats 5`, `--parse-iters 150`, `--eval-iters 1500`,
`--json-iters 30`, `--out results.json`.

The Rust part is built with the workspace release profile (`opt-level = "s"`,
thin LTO), which is the profile the app ships with. Every language uses its
standard JSON parser and its own optimised build. Numbers are machine-specific;
compare them on the same machine and at the same settings.

## Adding a language

Write one file that accepts `--workload <json>` (with `conditions` and
`profile`), `--payload <file>`, `--parse-iters`, `--eval-iters`,
`--json-iters` and `--repeats`, and prints one JSON object:

```json
{
  "language": "name",
  "runtime": "name and version",
  "checksums": { "parsed": 35, "eval": 0, "json": 0 },
  "times_ms": {
    "condition_parse": [0.0],
    "condition_eval": [0.0],
    "json_roundtrip": [0.0]
  }
}
```

The parser and evaluator must follow `crates/engine/src/catalog/condition.rs`
(three-valued logic, `known`/`unknown` probe unwrapping, the two derived
fields `cpu.x3d_dual_ccd` and `gpus[].frame_generation`). The JSON checksum is
the 32-bit FNV-style walk over sorted object keys and little-endian IEEE-754
float bits in `crosslang_bench.rs`; copy that function. Then add the runner to
`benchmarks/run.mjs`.
