// Cross-language benchmark, Go implementation. Implements the same condition
// parser/evaluator as crates/engine/src/catalog/condition.rs. See
// benchmarks/README.md.
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"os"
	"sort"
	"strconv"
	"strings"
	"time"
)

type options struct {
	workload   string
	payload    string
	parseIters int
	evalIters  int
	jsonIters  int
	repeats    int
}

func parseArgs(argv []string) (options, error) {
	o := options{parseIters: 150, evalIters: 1500, jsonIters: 30, repeats: 5}
	for i := 0; i < len(argv); i++ {
		arg := argv[i]
		next := func() (string, error) {
			i++
			if i >= len(argv) {
				return "", fmt.Errorf("%s needs a value", arg)
			}
			return argv[i], nil
		}
		switch arg {
		case "--workload":
			v, err := next()
			if err != nil {
				return o, err
			}
			o.workload = v
		case "--payload":
			v, err := next()
			if err != nil {
				return o, err
			}
			o.payload = v
		case "--parse-iters", "--eval-iters", "--json-iters", "--repeats":
			v, err := next()
			if err != nil {
				return o, err
			}
			n, err := strconv.Atoi(v)
			if err != nil || n < 0 {
				return o, fmt.Errorf("%s: invalid number", arg)
			}
			switch arg {
			case "--parse-iters":
				o.parseIters = n
			case "--eval-iters":
				o.evalIters = n
			case "--json-iters":
				o.jsonIters = n
			case "--repeats":
				o.repeats = n
			}
		default:
			return o, fmt.Errorf("unknown argument %s", arg)
		}
	}
	if o.repeats < 1 {
		o.repeats = 1
	}
	if o.workload == "" || o.payload == "" {
		return o, errors.New("--workload and --payload are required")
	}
	return o, nil
}

// ---- Condition language (catalog/condition.rs) ----

type token struct {
	kind  string
	value string
	num   int64
}

func tokenize(source string) ([]token, error) {
	var tokens []token
	isDigit := func(c byte) bool { return c >= '0' && c <= '9' }
	isAlpha := func(c byte) bool {
		return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_'
	}
	for i := 0; i < len(source); {
		c := source[i]
		switch {
		case c == ' ' || c == '\t' || c == '\n' || c == '\r':
			i++
		case c == '(' || c == ')' || c == ',':
			tokens = append(tokens, token{kind: string(c)})
			i++
		case c == '=' || c == '!' || c == '<' || c == '>':
			two := ""
			if i+1 < len(source) {
				two = source[i : i+2]
			}
			switch two {
			case "==", "!=", "<=", ">=":
				tokens = append(tokens, token{kind: "op", value: two})
				i += 2
			case "<", ">":
				tokens = append(tokens, token{kind: "op", value: string(c)})
				i++
			default:
				if c == '<' || c == '>' {
					tokens = append(tokens, token{kind: "op", value: string(c)})
					i++
				} else {
					return nil, fmt.Errorf("expected an operator at %d", i)
				}
			}
		case c == '"':
			end := strings.IndexByte(source[i+1:], '"')
			if end < 0 {
				return nil, fmt.Errorf("unterminated text at %d", i)
			}
			end += i + 1
			tokens = append(tokens, token{kind: "text", value: source[i+1 : end]})
			i = end + 1
		case isDigit(c):
			end := i
			for end < len(source) && isDigit(source[end]) {
				end++
			}
			n, err := strconv.ParseInt(source[i:end], 10, 64)
			if err != nil {
				return nil, fmt.Errorf("number is too large at %d", i)
			}
			tokens = append(tokens, token{kind: "num", num: n})
			i = end
		case isAlpha(c):
			end := i
			for end < len(source) && (isAlpha(source[end]) || isDigit(source[end]) || source[end] == '.') {
				end++
			}
			tokens = append(tokens, token{kind: "ident", value: source[i:end]})
			i = end
		default:
			return nil, fmt.Errorf("unexpected character at %d", i)
		}
	}
	return tokens, nil
}

type literal struct {
	kind string
	text string
	num  int64
	b    bool
}

type expr struct {
	kind    string
	value   bool
	text    string
	path    string
	op      string
	literal literal
	left    *expr
	right   *expr
	inner   *expr
}

type parser struct {
	tokens []token
	pos    int
}

func (p *parser) peek() (token, bool) {
	if p.pos < len(p.tokens) {
		return p.tokens[p.pos], true
	}
	return token{}, false
}

func (p *parser) keyword(word string) bool {
	t, ok := p.peek()
	return ok && t.kind == "ident" && t.value == word
}

func (p *parser) expect(kind string) (token, error) {
	if p.pos >= len(p.tokens) || p.tokens[p.pos].kind != kind {
		return token{}, fmt.Errorf("expected %s", kind)
	}
	t := p.tokens[p.pos]
	p.pos++
	return t, nil
}

func (p *parser) parseOr() (*expr, error) {
	left, err := p.parseAnd()
	if err != nil {
		return nil, err
	}
	for p.keyword("or") {
		p.pos++
		right, err := p.parseAnd()
		if err != nil {
			return nil, err
		}
		left = &expr{kind: "or", left: left, right: right}
	}
	return left, nil
}

func (p *parser) parseAnd() (*expr, error) {
	left, err := p.parseUnary()
	if err != nil {
		return nil, err
	}
	for p.keyword("and") {
		p.pos++
		right, err := p.parseUnary()
		if err != nil {
			return nil, err
		}
		left = &expr{kind: "and", left: left, right: right}
	}
	return left, nil
}

func (p *parser) parseUnary() (*expr, error) {
	if p.keyword("not") {
		p.pos++
		inner, err := p.parseUnary()
		if err != nil {
			return nil, err
		}
		return &expr{kind: "not", inner: inner}, nil
	}
	return p.parsePrimary()
}

func (p *parser) parsePrimary() (*expr, error) {
	t, ok := p.peek()
	if !ok {
		return nil, errors.New("expected a field, not, any or (")
	}
	if t.kind == "(" {
		p.pos++
		inner, err := p.parseOr()
		if err != nil {
			return nil, err
		}
		if _, err := p.expect(")"); err != nil {
			return nil, err
		}
		return inner, nil
	}
	if t.kind != "ident" {
		return nil, errors.New("expected a field, not, any or (")
	}
	p.pos++
	if t.value == "true" || t.value == "false" {
		return &expr{kind: "const", value: t.value == "true"}, nil
	}
	if t.value == "any" {
		if _, err := p.expect("("); err != nil {
			return nil, err
		}
		list, err := p.expect("ident")
		if err != nil {
			return nil, err
		}
		if _, err := p.expect(","); err != nil {
			return nil, err
		}
		inner, err := p.parseOr()
		if err != nil {
			return nil, err
		}
		if _, err := p.expect(")"); err != nil {
			return nil, err
		}
		return &expr{kind: "any", path: list.value, inner: inner}, nil
	}
	if p.keyword("has") {
		p.pos++
		text, err := p.expect("text")
		if err != nil {
			return nil, err
		}
		return &expr{kind: "has", path: t.value, text: text.value}, nil
	}
	if op, ok := p.peek(); ok && op.kind == "op" {
		p.pos++
		lit, ok := p.peek()
		if !ok {
			return nil, errors.New("expected a literal")
		}
		p.pos++
		var l literal
		switch lit.kind {
		case "text":
			l = literal{kind: "text", text: lit.value}
		case "num":
			l = literal{kind: "num", num: lit.num}
		case "ident":
			if lit.value == "true" || lit.value == "false" {
				l = literal{kind: "bool", b: lit.value == "true"}
			} else {
				return nil, errors.New("expected a literal")
			}
		default:
			return nil, errors.New("expected a literal")
		}
		return &expr{kind: "compare", path: t.value, op: op.value, literal: l}, nil
	}
	return &expr{kind: "flag", path: t.value}, nil
}

func parseCondition(source string) (*expr, error) {
	tokens, err := tokenize(source)
	if err != nil {
		return nil, err
	}
	p := &parser{tokens: tokens}
	e, err := p.parseOr()
	if err != nil {
		return nil, err
	}
	if p.pos < len(p.tokens) {
		return nil, errors.New("unexpected text after the condition")
	}
	return e, nil
}

const (
	truthFalse   = 0
	truthTrue    = 1
	truthUnknown = 2
)

func unwrapProbe(value any) (any, bool) {
	if m, ok := value.(map[string]any); ok && len(m) == 1 {
		if known, ok := m["known"]; ok {
			return known, true
		}
		if _, ok := m["unknown"]; ok {
			return nil, false
		}
	}
	return value, true
}

func resolve(scope any, path string) (any, bool) {
	value := scope
	for _, segment := range strings.Split(path, ".") {
		unwrapped, ok := unwrapProbe(value)
		if !ok {
			return nil, false
		}
		m, isMap := unwrapped.(map[string]any)
		if !isMap {
			return nil, false
		}
		next, exists := m[segment]
		if !exists {
			return nil, false
		}
		value = next
	}
	return unwrapProbe(value)
}

func compareValues(op string, actual any, lit literal) int {
	switch lit.kind {
	case "num":
		number, ok := actual.(float64)
		if !ok || number != float64(int64(number)) {
			return truthUnknown
		}
		value := int64(number)
		var result bool
		switch op {
		case "==":
			result = value == lit.num
		case "!=":
			result = value != lit.num
		case "<":
			result = value < lit.num
		case "<=":
			result = value <= lit.num
		case ">":
			result = value > lit.num
		case ">=":
			result = value >= lit.num
		default:
			return truthUnknown
		}
		if result {
			return truthTrue
		}
		return truthFalse
	case "text":
		text, ok := actual.(string)
		if !ok {
			return truthUnknown
		}
		if op == "==" {
			if text == lit.text {
				return truthTrue
			}
			return truthFalse
		}
		if text != lit.text {
			return truthTrue
		}
		return truthFalse
	case "bool":
		b, ok := actual.(bool)
		if !ok {
			return truthUnknown
		}
		if op == "==" {
			if b == lit.b {
				return truthTrue
			}
			return truthFalse
		}
		if b != lit.b {
			return truthTrue
		}
		return truthFalse
	}
	return truthUnknown
}

func evalExpr(e *expr, scope any) int {
	switch e.kind {
	case "const":
		if e.value {
			return truthTrue
		}
		return truthFalse
	case "not":
		inner := evalExpr(e.inner, scope)
		if inner == truthUnknown {
			return truthUnknown
		}
		return 1 - inner
	case "and":
		left := evalExpr(e.left, scope)
		if left == truthFalse {
			return truthFalse
		}
		right := evalExpr(e.right, scope)
		if right == truthFalse {
			return truthFalse
		}
		if left == truthUnknown {
			return truthUnknown
		}
		return right
	case "or":
		left := evalExpr(e.left, scope)
		if left == truthTrue {
			return truthTrue
		}
		right := evalExpr(e.right, scope)
		if right == truthTrue {
			return truthTrue
		}
		if left == truthUnknown {
			return truthUnknown
		}
		return right
	case "flag":
		value, ok := resolve(scope, e.path)
		if !ok {
			return truthUnknown
		}
		b, isBool := value.(bool)
		if !isBool {
			return truthUnknown
		}
		if b {
			return truthTrue
		}
		return truthFalse
	case "compare":
		value, ok := resolve(scope, e.path)
		if !ok {
			return truthUnknown
		}
		return compareValues(e.op, value, e.literal)
	case "has":
		value, ok := resolve(scope, e.path)
		if !ok {
			return truthUnknown
		}
		list, isList := value.([]any)
		if !isList {
			return truthUnknown
		}
		for _, item := range list {
			if text, ok := item.(string); ok && text == e.text {
				return truthTrue
			}
		}
		return truthFalse
	case "any":
		value, ok := resolve(scope, e.path)
		if !ok {
			return truthUnknown
		}
		list, isList := value.([]any)
		if !isList {
			return truthUnknown
		}
		unknown := false
		for _, item := range list {
			truth := evalExpr(e.inner, item)
			if truth == truthTrue {
				return truthTrue
			}
			if truth == truthUnknown {
				unknown = true
			}
		}
		if unknown {
			return truthUnknown
		}
		return truthFalse
	}
	return truthUnknown
}

// ---- Derived profile fields (Context::new in condition.rs) ----

func enrichProfile(profile map[string]any) {
	if cpu, ok := profile["cpu"].(map[string]any); ok {
		var derived any = map[string]any{"known": false}
		if vendor, _ := cpu["vendor"].(string); vendor == "amd" {
			if caches, ok := cpu["l3_cache_bytes"].(map[string]any); ok {
				if known, ok := caches["known"].([]any); ok {
					different := false
					for _, size := range known[1:] {
						if size != known[0] {
							different = true
							break
						}
					}
					derived = map[string]any{"known": len(known) >= 2 && different}
				} else if unknown, ok := caches["unknown"]; ok {
					derived = map[string]any{"unknown": unknown}
				}
			}
		}
		cpu["x3d_dual_ccd"] = derived
	}
	if gpus, ok := profile["gpus"].(map[string]any); ok {
		if list, ok := gpus["known"].([]any); ok {
			for _, item := range list {
				gpu, ok := item.(map[string]any)
				if !ok {
					continue
				}
				var derived any = map[string]any{"known": false}
				if vendor, _ := gpu["vendor"].(string); vendor == "nvidia" {
					if nameProbe, ok := gpu["name"].(map[string]any); ok {
						if nameValue, ok := nameProbe["known"]; ok {
							name := fmt.Sprint(nameValue)
							model := -1
							if idx := strings.Index(name, "RTX "); idx >= 0 {
								rest := name[idx+4:]
								end := 0
								for end < len(rest) && rest[end] >= '0' && rest[end] <= '9' {
									end++
								}
								if end == 4 {
									if n, err := strconv.Atoi(rest[:end]); err == nil {
										model = n
									}
								}
							}
							derived = map[string]any{
								"known": strings.Contains(name, "GeForce") && model >= 4000,
							}
						} else if unknown, ok := nameProbe["unknown"]; ok {
							derived = map[string]any{"unknown": unknown}
						}
					}
				}
				gpu["frame_generation"] = derived
			}
		}
	}
}

// ---- JSON checksum ----

func mix(hash uint32, b byte) uint32 {
	return (hash ^ uint32(b)) * 16777619
}

func mixString(hash uint32, text string) uint32 {
	for i := 0; i < len(text); i++ {
		hash = mix(hash, text[i])
	}
	return hash
}

func walk(value any, hash uint32) uint32 {
	switch v := value.(type) {
	case nil:
		return mix(hash, 0)
	case bool:
		if v {
			return mix(hash, 1)
		}
		return mix(hash, 2)
	case float64:
		hash = mix(hash, 3)
		bits := math.Float64bits(v)
		for i := 0; i < 8; i++ {
			hash = mix(hash, byte(bits>>(8*i)))
		}
		return hash
	case string:
		hash = mix(hash, 4)
		return mixString(hash, v)
	case []any:
		hash = mix(hash, 5)
		for _, item := range v {
			hash = walk(item, hash)
		}
		return mix(hash, 6)
	case map[string]any:
		hash = mix(hash, 7)
		keys := make([]string, 0, len(v))
		for key := range v {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		for _, key := range keys {
			hash = mixString(hash, key)
			hash = walk(v[key], hash)
		}
		return mix(hash, 8)
	}
	return hash
}

func jsonChecksum(value any) uint32 {
	return walk(value, 2166136261)
}

func measure(repeats int, work func() (uint32, error)) ([]float64, uint32, error) {
	checksum, err := work()
	if err != nil {
		return nil, 0, err
	}
	times := make([]float64, 0, repeats)
	for i := 0; i < repeats; i++ {
		started := time.Now()
		checksum, err = work()
		if err != nil {
			return nil, 0, err
		}
		times = append(times, float64(time.Since(started).Nanoseconds())/1e6)
	}
	return times, checksum, nil
}

func run() error {
	args, err := parseArgs(os.Args[1:])
	if err != nil {
		return err
	}
	workloadBytes, err := os.ReadFile(args.workload)
	if err != nil {
		return err
	}
	var workload struct {
		Conditions []string       `json:"conditions"`
		Profile    map[string]any `json:"profile"`
	}
	if err := json.Unmarshal(workloadBytes, &workload); err != nil {
		return err
	}
	enrichProfile(workload.Profile)
	payloadText, err := os.ReadFile(args.payload)
	if err != nil {
		return err
	}

	parsed := make([]*expr, 0, len(workload.Conditions))
	for _, source := range workload.Conditions {
		e, err := parseCondition(source)
		if err != nil {
			return fmt.Errorf("condition %q: %w", source, err)
		}
		parsed = append(parsed, e)
	}

	parseTimes, _, err := measure(args.repeats, func() (uint32, error) {
		var total uint32
		for i := 0; i < args.parseIters; i++ {
			for _, source := range workload.Conditions {
				if _, err := parseCondition(source); err != nil {
					return 0, err
				}
				total++
			}
		}
		return total, nil
	})
	if err != nil {
		return err
	}

	evalTimes, evalChecksum, err := measure(args.repeats, func() (uint32, error) {
		var acc uint32
		for i := 0; i < args.evalIters; i++ {
			for _, e := range parsed {
				acc = acc*31 + uint32(evalExpr(e, workload.Profile))
			}
		}
		return acc, nil
	})
	if err != nil {
		return err
	}

	payloadBytes := []byte(payloadText)
	jsonTimes, _, err := measure(args.repeats, func() (uint32, error) {
		var total uint32
		for i := 0; i < args.jsonIters; i++ {
			var value any
			if err := json.Unmarshal(payloadBytes, &value); err != nil {
				return 0, err
			}
			out, err := json.Marshal(value)
			if err != nil {
				return 0, err
			}
			total += uint32(len(out))
		}
		return total, nil
	})
	if err != nil {
		return err
	}
	var payloadValue any
	if err := json.Unmarshal(payloadBytes, &payloadValue); err != nil {
		return err
	}
	jsonHash := jsonChecksum(payloadValue)

	result := map[string]any{
		"language": "go",
		"runtime":  "go",
		"checksums": map[string]any{
			"parsed": len(parsed),
			"eval":   evalChecksum,
			"json":   jsonHash,
		},
		"times_ms": map[string]any{
			"condition_parse": parseTimes,
			"condition_eval":  evalTimes,
			"json_roundtrip":  jsonTimes,
		},
	}
	out, err := json.Marshal(result)
	if err != nil {
		return err
	}
	fmt.Println(string(out))
	return nil
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "bench:", err)
		os.Exit(1)
	}
}
