"""Cross-language benchmark, Python implementation.

Implements the same condition parser/evaluator as
crates/engine/src/catalog/condition.rs. See benchmarks/README.md.
"""

import json
import struct
import sys
import time


def parse_args(argv):
    options = {
        "workload": None,
        "payload": None,
        "parse_iters": 150,
        "eval_iters": 1500,
        "json_iters": 30,
        "repeats": 5,
    }
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg in ("--workload", "--payload"):
            i += 1
            if i >= len(argv):
                raise ValueError(f"{arg} needs a value")
            options[arg[2:]] = argv[i]
        elif arg in ("--parse-iters", "--eval-iters", "--json-iters", "--repeats"):
            i += 1
            if i >= len(argv):
                raise ValueError(f"{arg} needs a value")
            options[arg[2:].replace("-", "_")] = max(0, int(argv[i]))
        else:
            raise ValueError(f"unknown argument {arg}")
        i += 1
    if options["repeats"] < 1:
        options["repeats"] = 1
    if not options["workload"] or not options["payload"]:
        raise ValueError("--workload and --payload are required")
    return options


# ---- Condition language (catalog/condition.rs) ----

def tokenize(source):
    tokens = []
    i = 0
    n = len(source)
    while i < n:
        c = source[i]
        if c.isspace():
            i += 1
        elif c in "(),":
            tokens.append((c, None))
            i += 1
        elif c in "=!<>":
            two = source[i : i + 2]
            if two in ("==", "!=", "<=", ">="):
                tokens.append(("op", two))
                i += 2
            elif c in "<>":
                tokens.append(("op", c))
                i += 1
            else:
                raise ValueError(f"expected an operator at {i}")
        elif c == '"':
            end = source.find('"', i + 1)
            if end < 0:
                raise ValueError(f"unterminated text at {i}")
            tokens.append(("text", source[i + 1 : end]))
            i = end + 1
        elif "0" <= c <= "9":
            end = i
            while end < n and "0" <= source[end] <= "9":
                end += 1
            tokens.append(("num", int(source[i:end])))
            i = end
        elif ("a" <= c <= "z") or ("A" <= c <= "Z") or c == "_":
            end = i
            while end < n and (
                ("a" <= source[end] <= "z")
                or ("A" <= source[end] <= "Z")
                or ("0" <= source[end] <= "9")
                or source[end] in "_."
            ):
                end += 1
            tokens.append(("ident", source[i:end]))
            i = end
        else:
            raise ValueError(f"unexpected character at {i}")
    return tokens


class Parser:
    def __init__(self, tokens):
        self.tokens = tokens
        self.pos = 0

    def peek(self):
        if self.pos < len(self.tokens):
            return self.tokens[self.pos]
        return None

    def keyword(self, word):
        token = self.peek()
        return token is not None and token[0] == "ident" and token[1] == word

    def expect(self, kind):
        if self.pos >= len(self.tokens) or self.tokens[self.pos][0] != kind:
            raise ValueError(f"expected {kind}")
        token = self.tokens[self.pos]
        self.pos += 1
        return token

    def parse_or(self):
        left = self.parse_and()
        while self.keyword("or"):
            self.pos += 1
            left = ("or", left, self.parse_and())
        return left

    def parse_and(self):
        left = self.parse_unary()
        while self.keyword("and"):
            self.pos += 1
            left = ("and", left, self.parse_unary())
        return left

    def parse_unary(self):
        if self.keyword("not"):
            self.pos += 1
            return ("not", self.parse_unary())
        return self.parse_primary()

    def parse_primary(self):
        token = self.peek()
        if token is None:
            raise ValueError("expected a field, not, any or (")
        if token[0] == "(":
            self.pos += 1
            inner = self.parse_or()
            self.expect(")")
            return inner
        if token[0] != "ident":
            raise ValueError("expected a field, not, any or (")
        self.pos += 1
        word = token[1]
        if word in ("true", "false"):
            return ("const", word == "true")
        if word == "any":
            self.expect("(")
            list_name = self.expect("ident")[1]
            self.expect(",")
            inner = self.parse_or()
            self.expect(")")
            return ("any", list_name, inner)
        if self.keyword("has"):
            self.pos += 1
            text = self.expect("text")[1]
            return ("has", word, text)
        nxt = self.peek()
        if nxt is not None and nxt[0] == "op":
            self.pos += 1
            literal = self.peek()
            if literal is None:
                raise ValueError("expected a literal")
            self.pos += 1
            if literal[0] == "text":
                lit = ("text", literal[1])
            elif literal[0] == "num":
                lit = ("num", literal[1])
            elif literal[0] == "ident" and literal[1] in ("true", "false"):
                lit = ("bool", literal[1] == "true")
            else:
                raise ValueError("expected a literal")
            return ("compare", word, nxt[1], lit)
        return ("flag", word)


def parse_condition(source):
    parser = Parser(tokenize(source))
    expression = parser.parse_or()
    if parser.pos < len(parser.tokens):
        raise ValueError("unexpected text after the condition")
    return expression


TRUE, FALSE, UNKNOWN = 1, 0, 2


def unwrap_probe(value):
    if isinstance(value, dict) and len(value) == 1:
        if "known" in value:
            return True, value["known"]
        if "unknown" in value:
            return False, None
    return True, value


def resolve(scope, path):
    value = scope
    for segment in path.split("."):
        ok, value = unwrap_probe(value)
        if not ok or not isinstance(value, dict) or segment not in value:
            return False, None
        value = value[segment]
    return unwrap_probe(value)


def compare_values(op, actual, literal):
    kind, expected = literal
    if kind == "num":
        if type(actual) is not int:
            return UNKNOWN
        if op == "==":
            return TRUE if actual == expected else FALSE
        if op == "!=":
            return TRUE if actual != expected else FALSE
        if op == "<":
            return TRUE if actual < expected else FALSE
        if op == "<=":
            return TRUE if actual <= expected else FALSE
        if op == ">":
            return TRUE if actual > expected else FALSE
        if op == ">=":
            return TRUE if actual >= expected else FALSE
        return UNKNOWN
    if kind == "text":
        if not isinstance(actual, str):
            return UNKNOWN
        return (TRUE if actual == expected else FALSE) if op == "==" else (
            TRUE if actual != expected else FALSE
        )
    if kind == "bool":
        if type(actual) is not bool:
            return UNKNOWN
        return (TRUE if actual == expected else FALSE) if op == "==" else (
            TRUE if actual != expected else FALSE
        )
    return UNKNOWN


def eval_expr(expr, scope):
    kind = expr[0]
    if kind == "const":
        return TRUE if expr[1] else FALSE
    if kind == "not":
        inner = eval_expr(expr[1], scope)
        return UNKNOWN if inner == UNKNOWN else 1 - inner
    if kind == "and":
        left = eval_expr(expr[1], scope)
        if left == FALSE:
            return FALSE
        right = eval_expr(expr[2], scope)
        if right == FALSE:
            return FALSE
        return UNKNOWN if left == UNKNOWN else right
    if kind == "or":
        left = eval_expr(expr[1], scope)
        if left == TRUE:
            return TRUE
        right = eval_expr(expr[2], scope)
        if right == TRUE:
            return TRUE
        return UNKNOWN if left == UNKNOWN else right
    if kind == "flag":
        ok, value = resolve(scope, expr[1])
        if not ok or type(value) is not bool:
            return UNKNOWN
        return TRUE if value else FALSE
    if kind == "compare":
        ok, value = resolve(scope, expr[1])
        if not ok:
            return UNKNOWN
        return compare_values(expr[2], value, expr[3])
    if kind == "has":
        ok, value = resolve(scope, expr[1])
        if not ok or not isinstance(value, list):
            return UNKNOWN
        return TRUE if any(type(item) is str and item == expr[2] for item in value) else FALSE
    if kind == "any":
        ok, value = resolve(scope, expr[1])
        if not ok or not isinstance(value, list):
            return UNKNOWN
        unknown = False
        for item in value:
            truth = eval_expr(expr[2], item)
            if truth == TRUE:
                return TRUE
            if truth == UNKNOWN:
                unknown = True
        return UNKNOWN if unknown else FALSE
    return UNKNOWN


# ---- Derived profile fields (Context::new in condition.rs) ----

def enrich_profile(profile):
    cpu = profile.get("cpu")
    if isinstance(cpu, dict):
        if cpu.get("vendor") != "amd":
            derived = {"known": False}
        else:
            caches = cpu.get("l3_cache_bytes")
            if isinstance(caches, dict) and "known" in caches and isinstance(caches["known"], list):
                values = caches["known"]
                derived = {"known": len(values) >= 2 and any(v != values[0] for v in values)}
            elif isinstance(caches, dict) and "unknown" in caches:
                derived = {"unknown": caches["unknown"]}
            else:
                derived = {"known": False}
        cpu["x3d_dual_ccd"] = derived
    gpus = profile.get("gpus")
    if isinstance(gpus, dict) and isinstance(gpus.get("known"), list):
        for gpu in gpus["known"]:
            if not isinstance(gpu, dict):
                continue
            if gpu.get("vendor") != "nvidia":
                derived = {"known": False}
            else:
                name_probe = gpu.get("name")
                if isinstance(name_probe, dict) and "known" in name_probe:
                    name = str(name_probe["known"])
                    model = None
                    if "RTX " in name:
                        rest = name.split("RTX ", 1)[1]
                        digits = ""
                        for ch in rest:
                            if "0" <= ch <= "9":
                                digits += ch
                            else:
                                break
                        if len(digits) == 4:
                            model = int(digits)
                    derived = {
                        "known": "GeForce" in name and model is not None and model >= 4000
                    }
                elif isinstance(name_probe, dict) and "unknown" in name_probe:
                    derived = {"unknown": name_probe["unknown"]}
                else:
                    derived = {"known": False}
            gpu["frame_generation"] = derived
    return profile


# ---- JSON checksum ----

def mix(h, byte):
    return ((h ^ byte) * 16777619) & 0xFFFFFFFF


def mix_string(h, text):
    for byte in text.encode("utf-8"):
        h = mix(h, byte)
    return h


def walk(value, h):
    if value is None:
        return mix(h, 0)
    if value is True:
        return mix(h, 1)
    if value is False:
        return mix(h, 2)
    if type(value) is int or type(value) is float:
        h = mix(h, 3)
        for byte in struct.pack("<d", float(value)):
            h = mix(h, byte)
        return h
    if isinstance(value, str):
        return mix_string(mix(h, 4), value)
    if isinstance(value, list):
        h = mix(h, 5)
        for item in value:
            h = walk(item, h)
        return mix(h, 6)
    if isinstance(value, dict):
        h = mix(h, 7)
        for key in sorted(value):
            h = mix_string(h, key)
            h = walk(value[key], h)
        return mix(h, 8)
    return h


def json_checksum(value):
    return walk(value, 2166136261)


def measure(repeats, work):
    checksum = work()
    times = []
    for _ in range(repeats):
        started = time.perf_counter()
        checksum = work()
        times.append((time.perf_counter() - started) * 1000.0)
    return times, checksum


def main():
    args = parse_args(sys.argv[1:])
    with open(args["workload"], "r", encoding="utf-8") as handle:
        workload = json.load(handle)
    with open(args["payload"], "r", encoding="utf-8") as handle:
        payload_text = handle.read()

    profile = enrich_profile(workload["profile"])
    conditions = [parse_condition(source) for source in workload["conditions"]]

    def parse_work():
        total = 0
        for _ in range(args["parse_iters"]):
            for source in workload["conditions"]:
                parse_condition(source)
                total += 1
        return total & 0xFFFFFFFF

    parse_times, _ = measure(args["repeats"], parse_work)

    def eval_work():
        acc = 0
        for _ in range(args["eval_iters"]):
            for condition in conditions:
                acc = (acc * 31 + eval_expr(condition, profile)) & 0xFFFFFFFF
        return acc

    eval_times, eval_checksum = measure(args["repeats"], eval_work)

    def json_work():
        total = 0
        for _ in range(args["json_iters"]):
            value = json.loads(payload_text)
            total += len(json.dumps(value, separators=(",", ":"), ensure_ascii=False))
        return total & 0xFFFFFFFF

    json_times, _ = measure(args["repeats"], json_work)
    json_hash = json_checksum(json.loads(payload_text))

    result = {
        "language": "python",
        "runtime": f"python {sys.version.split()[0]}",
        "checksums": {
            "parsed": len(conditions),
            "eval": eval_checksum,
            "json": json_hash,
        },
        "times_ms": {
            "condition_parse": parse_times,
            "condition_eval": eval_times,
            "json_roundtrip": json_times,
        },
    }
    print(json.dumps(result))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:  # noqa: BLE001 - the CLI reports any failure as one line
        print(f"bench: {error}", file=sys.stderr)
        sys.exit(1)
