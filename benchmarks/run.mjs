#!/usr/bin/env node
// Runs the same benchmark workload in every available language and prints the
// measured times. The checksums must match across languages; a mismatch is an
// error, because then they did not do the same work.
//
// Usage: node benchmarks/run.mjs [--repeats 5] [--parse-iters 150]
//        [--eval-iters 1500] [--json-iters 30] [--out file.json]

import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const AREAS = [
  "power",
  "display",
  "gaming",
  "background",
  "network",
  "security",
  "apps",
  "ui",
  "storage",
  "privacy",
  "comfort",
];
const CASES = ["condition_parse", "condition_eval", "json_roundtrip"];

function parseArgs(argv) {
  const options = {
    repeats: 5,
    parseIters: 150,
    evalIters: 1500,
    jsonIters: 30,
    out: null,
    help: false,
  };
  for (let i = 2; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => {
      if (++i >= argv.length) throw new Error(`${arg} needs a value`);
      return argv[i];
    };
    switch (arg) {
      case "--repeats":
        options.repeats = Math.max(1, Number(next()));
        break;
      case "--parse-iters":
        options.parseIters = Math.max(1, Number(next()));
        break;
      case "--eval-iters":
        options.evalIters = Math.max(1, Number(next()));
        break;
      case "--json-iters":
        options.jsonIters = Math.max(1, Number(next()));
        break;
      case "--out":
        options.out = next();
        break;
      case "--help":
      case "-h":
        options.help = true;
        break;
      default:
        throw new Error(`unknown argument ${arg}`);
    }
  }
  for (const key of ["repeats", "parseIters", "evalIters", "jsonIters"]) {
    if (!Number.isFinite(options[key])) throw new Error(`${key} must be a number`);
  }
  return options;
}

function decodeTomlString(raw, quote) {
  if (quote === "'") return raw;
  return raw.replace(/\\(["\\])/g, "$1");
}

// The condition sources are read from the real catalogue files, so the
// benchmark runs the conditions this build ships with.
function extractConditions() {
  const found = new Set();
  for (const area of AREAS) {
    const file = join(root, "crates", "engine", "catalog", `${area}.toml`);
    const text = readFileSync(file, "utf8");
    for (const line of text.split(/\r?\n/)) {
      let match = line.match(/^\s*(?:applies_when|effective_when)\s*=\s*(['"])(.*)\1\s*$/);
      if (match) {
        found.add(decodeTomlString(match[2], match[1]));
        continue;
      }
      match = line.match(/^\s*blocked_when\s*=\s*\{\s*when\s*=\s*(['"])(.*?)\1/);
      if (match) found.add(decodeTomlString(match[2], match[1]));
    }
  }
  return [...found].sort();
}

// Synthetic payload in the exact stored shape of `Run` (run.rs, store.rs).
// It is not a real run: the items only exist to exercise JSON work.
function buildPayload() {
  const items = [];
  for (let i = 0; i < 300; i++) {
    items.push({
      tweak: `piece.${String(i).padStart(3, "0")}`,
      phase: (i % 3) + 1,
      status: i % 3 === 0 ? "applied" : "pending_reboot",
      snapshot: {
        taken_at: "2026-12-05T12:00:01Z",
        ops: [
          {
            op: i % 5,
            kind: "registry_value",
            target: {
              type: "registry",
              hive: i % 2 === 0 ? "machine" : "user",
              key: `SOFTWARE\\OSSI\\Benchmark\\Key${i % 17}`,
              name: `Value${i}`,
            },
            before: { kind: "dword", value: i * 7919 },
            written: { kind: "dword", value: i * 104729 },
            created: [],
          },
        ],
      },
      error: null,
    });
  }
  return {
    id: "0001a2b3c4d5e6f7",
    schema: 1,
    plan: "optimized",
    scan_id: "benchmark",
    catalog_version: 3,
    started_at: "2026-12-05T12:00:00Z",
    finished_at: "2026-12-05T12:00:30Z",
    state: "completed",
    restore_point: {
      outcome: "created",
      sequence: 42,
      created_at: "2026-12-05T12:00:00Z",
      code: null,
      duration_ms: 1234,
    },
    items,
    measurements: { before: null, after: null },
    undo: [],
    confirmed_at: null,
    reopen: null,
  };
}

function hasCommand(command, args = []) {
  if (command.includes("/") || command.includes("\\")) return existsSync(command);
  const result = spawnSync(command, args, { encoding: "utf8", windowsHide: true });
  return !result.error && result.status === 0;
}

function findPython() {
  const candidates = [];
  if (process.env.PYTHON) candidates.push({ command: process.env.PYTHON, prefix: [] });
  candidates.push({ command: "python3", prefix: [] });
  candidates.push({ command: "python", prefix: [] });
  candidates.push({ command: "py", prefix: ["-3"] });
  for (const candidate of candidates) {
    const result = spawnSync(candidate.command, [...candidate.prefix, "--version"], {
      encoding: "utf8",
      windowsHide: true,
    });
    const text = `${result.stdout ?? ""}${result.stderr ?? ""}`;
    if (!result.error && result.status === 0 && /Python \d/.test(text)) return candidate;
  }
  return null;
}

function buildRust() {
  const result = spawnSync(
    "cargo",
    ["build", "--release", "-p", "ossi-engine", "--example", "crosslang_bench"],
    { cwd: root, stdio: ["ignore", "ignore", "inherit"] },
  );
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error("cargo build of the Rust benchmark failed");
  const exe = join(
    root,
    "target",
    "release",
    "examples",
    process.platform === "win32" ? "crosslang_bench.exe" : "crosslang_bench",
  );
  if (!existsSync(exe)) throw new Error(`Rust benchmark binary missing: ${exe}`);
  return exe;
}

function buildGo(tmp) {
  if (!hasCommand("go", ["version"])) return null;
  const out = join(tmp, process.platform === "win32" ? "go-bench.exe" : "go-bench");
  const result = spawnSync("go", ["build", "-o", out, "."], {
    cwd: join(here, "go"),
    stdio: ["ignore", "ignore", "inherit"],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error("go build of the benchmark failed");
  return out;
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

function formatMs(value) {
  if (value >= 100) return `${value.toFixed(1)} ms`;
  if (value >= 1) return `${value.toFixed(2)} ms`;
  if (value >= 0.01) return `${value.toFixed(3)} ms`;
  return `${value.toFixed(4)} ms`;
}

function pad(text, width) {
  return String(text).padEnd(width);
}

function printTable(title, rows, languages, values) {
  const first = Math.max(16, title.length);
  console.log(`\n${title}`);
  const header = `${pad("", first)}${languages.map((l) => pad(l, 13)).join("")}`;
  console.log(header.trimEnd());
  for (const testCase of CASES) {
    const cells = languages.map((language) => pad(formatMs(values[language][testCase]), 13));
    console.log(`${pad(testCase, first)}${cells.join("").trimEnd()}`);
  }
}

function run() {
  const options = parseArgs(process.argv);
  if (options.help) {
    console.log(
      "Usage: node benchmarks/run.mjs [--repeats 5] [--parse-iters 150] [--eval-iters 1500] [--json-iters 30] [--out file.json]",
    );
    return;
  }

  const conditions = extractConditions();
  const profilePath = join(root, "crates", "engine", "tests", "profiles", "intel_hybrid.json");
  const profile = JSON.parse(readFileSync(profilePath, "utf8"));
  const tmp = mkdtempSync(join(tmpdir(), "ossi-optimizer-bench-"));
  const skipped = [];
  try {
    const workloadPath = join(tmp, "workload.json");
    writeFileSync(workloadPath, JSON.stringify({ conditions, profile }));
    const payloadText = JSON.stringify(buildPayload());
    const payloadPath = join(tmp, "payload.json");
    writeFileSync(payloadPath, payloadText);

    const common = [
      "--workload",
      workloadPath,
      "--payload",
      payloadPath,
      "--parse-iters",
      String(options.parseIters),
      "--eval-iters",
      String(options.evalIters),
      "--json-iters",
      String(options.jsonIters),
      "--repeats",
      String(options.repeats),
    ];

    const runners = [];
    runners.push({ language: "rust", command: buildRust(), args: common });
    runners.push({
      language: "node",
      command: process.execPath,
      args: [join(here, "js", "bench.mjs"), ...common],
    });
    const bun = process.env.BUN || "bun";
    if (hasCommand(bun, ["--version"])) {
      runners.push({ language: "bun", command: bun, args: [join(here, "js", "bench.mjs"), ...common] });
    } else {
      skipped.push("bun (not installed)");
    }
    const goBinary = buildGo(tmp);
    if (goBinary) {
      runners.push({ language: "go", command: goBinary, args: common });
    } else {
      skipped.push("go (not installed)");
    }
    const python = findPython();
    if (python) {
      runners.push({
        language: "python",
        command: python.command,
        args: [...python.prefix, join(here, "python", "bench.py"), ...common],
      });
    } else {
      skipped.push("python (not installed; set PYTHON to the interpreter)");
    }

    const results = [];
    for (const runner of runners) {
      const spawned = spawnSync(runner.command, runner.args, {
        encoding: "utf8",
        maxBuffer: 64 * 1024 * 1024,
        windowsHide: true,
      });
      if (spawned.error) throw spawned.error;
      if (spawned.status !== 0) {
        throw new Error(
          `${runner.language} benchmark failed (exit ${spawned.status}): ${(spawned.stderr ?? "").trim()}`,
        );
      }
      const lines = (spawned.stdout ?? "").trim().split(/\r?\n/);
      let result;
      try {
        result = JSON.parse(lines[lines.length - 1]);
      } catch {
        throw new Error(`${runner.language} did not print JSON: ${spawned.stdout}`);
      }
      if (result.language !== runner.language) {
        throw new Error(`${runner.language} reported itself as ${result.language}`);
      }
      results.push(result);
    }
    if (results.length === 0) throw new Error("no benchmark language could run");

    const reference = results[0];
    for (const result of results) {
      for (const key of ["parsed", "eval", "json"]) {
        if (result.checksums[key] !== reference.checksums[key]) {
          throw new Error(
            `checksum mismatch for ${key}: ${reference.language}=${reference.checksums[key]} ` +
              `${result.language}=${result.checksums[key]}`,
          );
        }
      }
    }

    const languages = results.map((result) => result.language);
    const medians = {};
    for (const result of results) {
      medians[result.language] = {};
      for (const testCase of CASES) {
        if (!Array.isArray(result.times_ms[testCase]) || result.times_ms[testCase].length === 0) {
          throw new Error(`${result.language} has no timings for ${testCase}`);
        }
        medians[result.language][testCase] = median(result.times_ms[testCase]);
      }
    }

    console.log("OSSI Optimizer cross-language benchmark");
    console.log(`Workload: ${conditions.length} real catalogue conditions, profile intel_hybrid.json`);
    console.log(
      `Payload: ${(Buffer.byteLength(payloadText) / 1024).toFixed(1)} KB synthetic run JSON; ` +
        `${options.repeats} rounds with 1 warm-up`,
    );
    console.log(
      `Per round: parse x${options.parseIters}, eval x${options.evalIters}, json x${options.jsonIters}`,
    );
    printTable("Median milliseconds per round (lower is better)", CASES, languages, medians);

    const relative = {};
    for (const language of languages) relative[language] = {};
    for (const testCase of CASES) {
      const fastest = Math.min(...languages.map((language) => medians[language][testCase]));
      for (const language of languages) {
        relative[language][testCase] = `${(medians[language][testCase] / fastest).toFixed(2)}x`;
      }
    }
    console.log("\nRelative to the fastest language (fastest = 1.00x)");
    const first = 16;
    console.log(`${pad("", first)}${languages.map((l) => pad(l, 13)).join("").trimEnd()}`);
    for (const testCase of CASES) {
      const cells = languages.map((language) => pad(relative[language][testCase], 13));
      console.log(`${pad(testCase, first)}${cells.join("").trimEnd()}`);
    }

    console.log(`\nChecksums match: parsed=${reference.checksums.parsed}, eval=${reference.checksums.eval}, json=${reference.checksums.json}`);
    for (const result of results) {
      console.log(`  ${pad(result.language, 8)}${result.runtime}`);
    }
    for (const note of skipped) console.log(`  skipped: ${note}`);
    const rust = results.find((result) => result.language === "rust");
    if (rust?.engine) {
      console.log(
        `\nRust engine cases (same build): catalogue load ${formatMs(median(rust.engine.catalog_load_ms))} ` +
          `for ${rust.engine.catalog_tweaks} tweaks / ${rust.engine.catalog_conditions} conditions, ` +
          `plan build ${formatMs(median(rust.engine.plan_build_ms))} for both plans (fixed NotApplied scan)`,
      );
    }

    if (options.out) {
      writeFileSync(
        options.out,
        `${JSON.stringify({ config: options, conditions: conditions.length, results }, null, 2)}\n`,
      );
      console.log(`\nWrote ${options.out}`);
    }
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

try {
  run();
} catch (error) {
  console.error(`bench: ${error instanceof Error ? error.message : String(error)}`);
  process.exitCode = 1;
}
