// Cross-language benchmark, JavaScript implementation (Node.js and Bun).
// Implements the same condition parser/evaluator as
// crates/engine/src/catalog/condition.rs. See benchmarks/README.md.

import { readFileSync } from "node:fs";
import { resolve as resolvePath } from "node:path";
import { fileURLToPath } from "node:url";

function parseArgs(argv) {
  const options = {
    workload: null,
    payload: null,
    parseIters: 150,
    evalIters: 1500,
    jsonIters: 30,
    repeats: 5,
  };
  for (let i = 2; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => {
      if (++i >= argv.length) throw new Error(`${arg} needs a value`);
      return argv[i];
    };
    switch (arg) {
      case "--workload":
        options.workload = next();
        break;
      case "--payload":
        options.payload = next();
        break;
      case "--parse-iters":
        options.parseIters = Number(next());
        break;
      case "--eval-iters":
        options.evalIters = Number(next());
        break;
      case "--json-iters":
        options.jsonIters = Number(next());
        break;
      case "--repeats":
        options.repeats = Math.max(1, Number(next()));
        break;
      default:
        throw new Error(`unknown argument ${arg}`);
    }
  }
  if (!options.workload || !options.payload) {
    throw new Error("--workload and --payload are required");
  }
  return options;
}

// ---- Condition language (catalog/condition.rs) ----

function tokenize(source) {
  const tokens = [];
  let i = 0;
  const n = source.length;
  const isDigit = (c) => c >= "0" && c <= "9";
  const isAlpha = (c) => (c >= "a" && c <= "z") || (c >= "A" && c <= "Z") || c === "_";
  const isAlnum = (c) => isAlpha(c) || isDigit(c);
  while (i < n) {
    const c = source[i];
    if (c === " " || c === "\t" || c === "\n" || c === "\r") {
      i++;
    } else if (c === "(" || c === ")" || c === ",") {
      tokens.push({ kind: c });
      i++;
    } else if (c === "=" || c === "!" || c === "<" || c === ">") {
      const two = source.slice(i, i + 2);
      if (two === "==" || two === "!=" || two === "<=" || two === ">=") {
        tokens.push({ kind: "op", value: two });
        i += 2;
      } else if (c === "<" || c === ">") {
        tokens.push({ kind: "op", value: c });
        i++;
      } else {
        throw new Error(`expected ==, !=, <, <=, > or >= at ${i}`);
      }
    } else if (c === '"') {
      const end = source.indexOf('"', i + 1);
      if (end < 0) throw new Error(`unterminated text at ${i}`);
      tokens.push({ kind: "text", value: source.slice(i + 1, end) });
      i = end + 1;
    } else if (isDigit(c)) {
      let end = i;
      while (end < n && isDigit(source[end])) end++;
      tokens.push({ kind: "num", value: Number(source.slice(i, end)) });
      i = end;
    } else if (isAlpha(c)) {
      let end = i;
      while (end < n && (isAlnum(source[end]) || source[end] === ".")) end++;
      tokens.push({ kind: "ident", value: source.slice(i, end) });
      i = end;
    } else {
      throw new Error(`unexpected character at ${i}`);
    }
  }
  return tokens;
}

function parseCondition(source) {
  const tokens = tokenize(source);
  let pos = 0;
  const peek = () => (pos < tokens.length ? tokens[pos] : null);
  const keyword = (word) => {
    const token = peek();
    return token !== null && token.kind === "ident" && token.value === word;
  };
  const expect = (kind, what) => {
    const token = tokens[pos++];
    if (!token || token.kind !== kind) throw new Error(`expected ${what}`);
    return token;
  };
  function parseOr() {
    let left = parseAnd();
    while (keyword("or")) {
      pos++;
      left = { kind: "or", left, right: parseAnd() };
    }
    return left;
  }
  function parseAnd() {
    let left = parseUnary();
    while (keyword("and")) {
      pos++;
      left = { kind: "and", left, right: parseUnary() };
    }
    return left;
  }
  function parseUnary() {
    if (keyword("not")) {
      pos++;
      return { kind: "not", inner: parseUnary() };
    }
    return parsePrimary();
  }
  function parsePrimary() {
    const token = peek();
    if (!token) throw new Error("expected a field, not, any or (");
    if (token.kind === "(") {
      pos++;
      const inner = parseOr();
      expect(")", ")");
      return inner;
    }
    if (token.kind !== "ident") {
      throw new Error("expected a field, not, any or (");
    }
    pos++;
    if (token.value === "true" || token.value === "false") {
      return { kind: "const", value: token.value === "true" };
    }
    if (token.value === "any") {
      expect("(", "( after any");
      const list = expect("ident", "a list field").value;
      expect(",", ", after the list");
      const inner = parseOr();
      expect(")", ")");
      return { kind: "any", list, inner };
    }
    if (keyword("has")) {
      pos++;
      const text = expect("text", "text after has").value;
      return { kind: "has", path: token.value, text };
    }
    const op = peek();
    if (op && op.kind === "op") {
      pos++;
      const literal = tokens[pos++];
      if (!literal) throw new Error("expected text, a number, true or false");
      if (literal.kind === "text") {
        return { kind: "compare", path: token.value, op: op.value, literal: { kind: "text", value: literal.value } };
      }
      if (literal.kind === "num") {
        return { kind: "compare", path: token.value, op: op.value, literal: { kind: "num", value: literal.value } };
      }
      if (literal.kind === "ident" && (literal.value === "true" || literal.value === "false")) {
        return { kind: "compare", path: token.value, op: op.value, literal: { kind: "bool", value: literal.value === "true" } };
      }
      throw new Error("expected text, a number, true or false");
    }
    return { kind: "flag", path: token.value };
  }
  const expr = parseOr();
  if (pos < tokens.length) throw new Error("unexpected text after the condition");
  return expr;
}

// Truth as numbers: 1 true, 0 false, 2 unknown.
const TRUE = 1;
const FALSE = 0;
const UNKNOWN = 2;

function unwrapProbe(value) {
  if (value !== null && typeof value === "object" && !Array.isArray(value)) {
    const keys = Object.keys(value);
    if (keys.length === 1) {
      if (keys[0] === "known") return { ok: true, value: value.known };
      if (keys[0] === "unknown") return { ok: false, value: null };
    }
  }
  return { ok: true, value };
}

function resolve(scope, path) {
  let value = scope;
  for (const segment of path.split(".")) {
    const outer = unwrapProbe(value);
    if (!outer.ok) return { ok: false, value: null };
    value = outer.value;
    if (value === null || typeof value !== "object" || Array.isArray(value) || !(segment in value)) {
      return { ok: false, value: null };
    }
    value = value[segment];
  }
  return unwrapProbe(value);
}

function compareValues(op, actual, literal) {
  if (literal.kind === "num") {
    if (typeof actual !== "number" || !Number.isInteger(actual)) return UNKNOWN;
    switch (op) {
      case "==":
        return actual === literal.value ? TRUE : FALSE;
      case "!=":
        return actual !== literal.value ? TRUE : FALSE;
      case "<":
        return actual < literal.value ? TRUE : FALSE;
      case "<=":
        return actual <= literal.value ? TRUE : FALSE;
      case ">":
        return actual > literal.value ? TRUE : FALSE;
      case ">=":
        return actual >= literal.value ? TRUE : FALSE;
      default:
        return UNKNOWN;
    }
  }
  if (literal.kind === "text") {
    if (typeof actual !== "string") return UNKNOWN;
    return (op === "==" ? actual === literal.value : actual !== literal.value) ? TRUE : FALSE;
  }
  if (literal.kind === "bool") {
    if (typeof actual !== "boolean") return UNKNOWN;
    return (op === "==" ? actual === literal.value : actual !== literal.value) ? TRUE : FALSE;
  }
  return UNKNOWN;
}

function evalExpr(expr, scope) {
  switch (expr.kind) {
    case "const":
      return expr.value ? TRUE : FALSE;
    case "not": {
      const inner = evalExpr(expr.inner, scope);
      return inner === UNKNOWN ? UNKNOWN : 1 - inner;
    }
    case "and": {
      const left = evalExpr(expr.left, scope);
      if (left === FALSE) return FALSE;
      const right = evalExpr(expr.right, scope);
      if (right === FALSE) return FALSE;
      if (left === UNKNOWN) return UNKNOWN;
      return right;
    }
    case "or": {
      const left = evalExpr(expr.left, scope);
      if (left === TRUE) return TRUE;
      const right = evalExpr(expr.right, scope);
      if (right === TRUE) return TRUE;
      if (left === UNKNOWN) return UNKNOWN;
      return right;
    }
    case "flag": {
      const found = resolve(scope, expr.path);
      if (!found.ok || typeof found.value !== "boolean") return UNKNOWN;
      return found.value ? TRUE : FALSE;
    }
    case "compare": {
      const found = resolve(scope, expr.path);
      if (!found.ok) return UNKNOWN;
      return compareValues(expr.op, found.value, expr.literal);
    }
    case "has": {
      const found = resolve(scope, expr.path);
      if (!found.ok || !Array.isArray(found.value)) return UNKNOWN;
      return found.value.some((item) => typeof item === "string" && item === expr.text) ? TRUE : FALSE;
    }
    case "any": {
      const found = resolve(scope, expr.list);
      if (!found.ok || !Array.isArray(found.value)) return UNKNOWN;
      let unknown = false;
      for (const item of found.value) {
        const truth = evalExpr(expr.inner, item);
        if (truth === TRUE) return TRUE;
        if (truth === UNKNOWN) unknown = true;
      }
      return unknown ? UNKNOWN : FALSE;
    }
    default:
      return UNKNOWN;
  }
}

// Derived fields added by Context::new in condition.rs.
function enrichProfile(profile) {
  const cpu = profile.cpu;
  if (cpu) {
    let derived;
    if (cpu.vendor !== "amd") {
      derived = { known: false };
    } else {
      const caches = cpu.l3_cache_bytes;
      if (caches && Object.prototype.hasOwnProperty.call(caches, "known") && Array.isArray(caches.known)) {
        derived = {
          known: caches.known.length >= 2 && caches.known.some((size) => size !== caches.known[0]),
        };
      } else if (caches && Object.prototype.hasOwnProperty.call(caches, "unknown")) {
        derived = { unknown: caches.unknown };
      } else {
        derived = { known: false };
      }
    }
    cpu.x3d_dual_ccd = derived;
  }
  const gpus = profile.gpus && profile.gpus.known;
  if (Array.isArray(gpus)) {
    for (const gpu of gpus) {
      let derived;
      if (gpu.vendor !== "nvidia") {
        derived = { known: false };
      } else {
        const nameProbe = gpu.name;
        if (nameProbe && Object.prototype.hasOwnProperty.call(nameProbe, "known")) {
          const name = String(nameProbe.known);
          const after = name.includes("RTX ") ? name.split("RTX ")[1] : null;
          let model = null;
          if (after !== null) {
            let digits = "";
            for (const ch of after) {
              if (ch >= "0" && ch <= "9") digits += ch;
              else break;
            }
            if (digits.length === 4) model = Number(digits);
          }
          derived = { known: name.includes("GeForce") && model !== null && model >= 4000 };
        } else if (nameProbe && Object.prototype.hasOwnProperty.call(nameProbe, "unknown")) {
          derived = { unknown: nameProbe.unknown };
        } else {
          derived = { known: false };
        }
      }
      gpu.frame_generation = derived;
    }
  }
  return profile;
}

// ---- JSON checksum (same canonical walk in every language) ----

function mix(hash, byte) {
  return Math.imul(hash ^ byte, 16777619) >>> 0;
}

const encoder = new TextEncoder();
const numberScratch = new DataView(new ArrayBuffer(8));

function mixString(hash, text) {
  let h = hash;
  for (const byte of encoder.encode(text)) h = mix(h, byte);
  return h;
}

function walk(value, hash) {
  let h = hash;
  if (value === null) return mix(h, 0);
  if (value === true) return mix(h, 1);
  if (value === false) return mix(h, 2);
  if (typeof value === "number") {
    h = mix(h, 3);
    numberScratch.setFloat64(0, value, true);
    for (let i = 0; i < 8; i++) h = mix(h, numberScratch.getUint8(i));
    return h;
  }
  if (typeof value === "string") {
    h = mix(h, 4);
    return mixString(h, value);
  }
  if (Array.isArray(value)) {
    h = mix(h, 5);
    for (const item of value) h = walk(item, h);
    return mix(h, 6);
  }
  if (typeof value === "object") {
    h = mix(h, 7);
    const keys = Object.keys(value).sort();
    for (const key of keys) {
      h = mixString(h, key);
      h = walk(value[key], h);
    }
    return mix(h, 8);
  }
  return h;
}

function jsonChecksum(value) {
  return walk(value, 2166136261) >>> 0;
}

function measure(repeats, work) {
  let checksum = work();
  const times = [];
  for (let i = 0; i < repeats; i++) {
    const started = performance.now();
    checksum = work();
    times.push(performance.now() - started);
  }
  return { times, checksum };
}

function main() {
  const args = parseArgs(process.argv);
  const workload = JSON.parse(readFileSync(args.workload, "utf8"));
  const payloadText = readFileSync(args.payload, "utf8");
  const profile = enrichProfile(workload.profile);
  const conditions = workload.conditions.map(parseCondition);

  const parseCase = measure(args.repeats, () => {
    let total = 0;
    for (let i = 0; i < args.parseIters; i++) {
      let count = 0;
      for (const source of workload.conditions) {
        parseCondition(source);
        count++;
      }
      total = (total + count) >>> 0;
    }
    return total;
  });

  const evalCase = measure(args.repeats, () => {
    let acc = 0;
    for (let i = 0; i < args.evalIters; i++) {
      for (const condition of conditions) {
        const code = evalExpr(condition, profile);
        acc = (Math.imul(acc, 31) + code) >>> 0;
      }
    }
    return acc;
  });

  const jsonCase = measure(args.repeats, () => {
    let total = 0;
    for (let i = 0; i < args.jsonIters; i++) {
      const value = JSON.parse(payloadText);
      const text = JSON.stringify(value);
      total = (total + text.length) >>> 0;
    }
    return total;
  });
  const jsonHash = jsonChecksum(JSON.parse(payloadText));

  const isBun = typeof Bun !== "undefined";
  const runtime = isBun ? `bun ${Bun.version}` : `node ${process.versions.node}`;
  const result = {
    language: isBun ? "bun" : "node",
    runtime,
    checksums: {
      parsed: conditions.length,
      eval: evalCase.checksum,
      json: jsonHash,
    },
    times_ms: {
      condition_parse: parseCase.times,
      condition_eval: evalCase.times,
      json_roundtrip: jsonCase.times,
    },
  };
  process.stdout.write(`${JSON.stringify(result)}\n`);
}

export { enrichProfile, evalExpr, parseCondition };

function invokedDirectly() {
  const entry = process.argv[1];
  if (!entry) return false;
  try {
    const self = fileURLToPath(import.meta.url).toLowerCase();
    const invoked = resolvePath(entry).toLowerCase();
    return self === invoked;
  } catch {
    return false;
  }
}

if (invokedDirectly()) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`bench: ${error instanceof Error ? error.message : String(error)}\n`);
    process.exitCode = 1;
  }
}
