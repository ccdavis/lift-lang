//! Table-driven tests for the semantic analyser (`Expr::prepare`).
//!
//! Every rule in `docs/SEMANTICS.md` that the type checker enforces has at
//! least one accepting and one rejecting program here. A rejecting case pins
//! the error kind, a message substring, and the exact source text the error's
//! span covers, so a regression in *where* an error is reported fails as
//! loudly as one in *whether* it is.

use lift_lang::grammar;
use lift_lang::semantic::{determine_type_with_symbols, CompileError, CompileErrorType};
use lift_lang::symboltable::SymbolTable;
use lift_lang::syntax::{DataType, Expr};

use CompileErrorType::{Name, Structure, TypeCheck};

/// Parse and analyse `src` with a fresh symbol table.
fn prepare(src: &str) -> (Result<(), Vec<CompileError>>, SymbolTable, Expr) {
    let mut ast = grammar::ProgramParser::new()
        .parse(src)
        .unwrap_or_else(|e| panic!("parse error in test program {src:?}: {e}"));
    let mut symbols = SymbolTable::new();
    let result = ast.prepare(&mut symbols);
    (result, symbols, ast)
}

fn errors(src: &str) -> Vec<CompileError> {
    match prepare(src).0 {
        Ok(()) => panic!("expected an error for {src:?}, but it was accepted"),
        Err(errors) => errors,
    }
}

/// The substring of `src` covered by an error's span.
fn covered<'a>(src: &'a str, e: &CompileError) -> &'a str {
    &src[e.span().start()..e.span().end()]
}

struct Reject {
    name: &'static str,
    src: &'static str,
    kind: CompileErrorType,
    message: &'static str,
    covered: &'static str,
}

/// Run every case and report every failure at once.
fn check_rejects(cases: &[Reject]) {
    let mut failures = Vec::new();
    for case in cases {
        let (result, _, _) = prepare(case.src);
        let Err(errors) = result else {
            failures.push(format!("{}: accepted, expected an error", case.name));
            continue;
        };
        let first = &errors[0];
        if *first.kind() != case.kind {
            failures.push(format!(
                "{}: kind {:?}, expected {:?} ({})",
                case.name,
                first.kind(),
                case.kind,
                first.message()
            ));
        }
        if !first.message().contains(case.message) {
            failures.push(format!(
                "{}: message {:?} does not contain {:?}",
                case.name,
                first.message(),
                case.message
            ));
        }
        let got = covered(case.src, first);
        if got != case.covered {
            failures.push(format!(
                "{}: span covers {:?}, expected {:?} ({})",
                case.name,
                got,
                case.covered,
                first.message()
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn check_accepts(cases: &[(&str, &str)]) {
    let mut failures = Vec::new();
    for (name, src) in cases {
        if let Err(errors) = prepare(src).0 {
            let rendered: Vec<String> = errors
                .iter()
                .map(|e| format!("{} at {:?}", e.message(), covered(src, e)))
                .collect();
            failures.push(format!("{name}: rejected: {}", rendered.join("; ")));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

// ----------------------------------------------------------------------------
// Int and Flt never convert implicitly at a boundary (F-1)
// ----------------------------------------------------------------------------

#[test]
fn numeric_types_do_not_mix_at_boundaries() {
    check_rejects(&[
        Reject {
            name: "flt into Int let",
            src: "let x: Int = 2.5",
            kind: TypeCheck,
            message: "type annotation mismatch for 'x': expected Int, got Flt",
            covered: "2.5",
        },
        Reject {
            name: "int into Flt let",
            src: "let x: Flt = 1",
            kind: TypeCheck,
            message: "type annotation mismatch for 'x': expected Flt, got Int",
            covered: "1",
        },
        Reject {
            name: "flt into Int parameter",
            src: "function f(n: Int): Int { n };\nf(n: 2.5)",
            kind: TypeCheck,
            message: "type mismatch for argument 'n' of function 'f': expected Int, got Flt",
            covered: "2.5",
        },
        Reject {
            name: "mixed list",
            src: "let l = [1, 2.5]",
            kind: TypeCheck,
            message: "List elements must have compatible types: expected Int, got Flt",
            covered: "2.5",
        },
        Reject {
            name: "mixed map values",
            src: "let m = #{'a': 1, 'b': 2.5}",
            kind: TypeCheck,
            message: "Map value type mismatch: expected Int, got Flt",
            covered: "2.5",
        },
        Reject {
            name: "flt assigned to Int variable",
            src: "let var x = 1;\nx := 2.5",
            kind: TypeCheck,
            message: "cannot assign to 'x': expected Int, got Flt",
            covered: "2.5",
        },
        Reject {
            name: "int returned from Flt function",
            src: "function f(): Flt { 1 }",
            kind: TypeCheck,
            message:
                "function body type does not match the declared return type: expected Flt, got Int",
            covered: "1",
        },
        Reject {
            name: "flt into Int struct field",
            src: "type P = struct (x: Int);\nlet p = P(x: 2.5)",
            kind: TypeCheck,
            message: "type mismatch for field 'x' of struct 'P': expected Int, got Flt",
            covered: "2.5",
        },
    ]);
}

#[test]
fn numeric_types_mix_inside_operators() {
    check_accepts(&[
        (
            "arithmetic and comparison",
            "let a = 1 + 2.5;\nlet b: Flt = 2.0 * 3;\nlet c = 1 < 2.5;\nlet d = 1 = 1.0;\noutput(a, b, c, d)",
        ),
        (
            "float everywhere",
            "function half(x: Flt): Flt { x / 2.0 };\nlet v: Flt = half(x: 3.0);\noutput(v)",
        ),
    ]);
}

// ----------------------------------------------------------------------------
// Keyword arguments (F-2)
// ----------------------------------------------------------------------------

#[test]
fn keyword_arguments_are_checked_by_name() {
    check_rejects(&[
        Reject {
            name: "unknown parameter",
            src: "function f(n: Int, m: Int): Int { n + m };\nf(n: 1, z: 2)",
            kind: Name,
            message: "no parameter named 'z' in function 'f'; parameters are n, m",
            covered: "z: 2",
        },
        Reject {
            name: "duplicate argument",
            src: "function f(n: Int, m: Int): Int { n + m };\nf(n: 1, n: 2)",
            kind: Structure,
            message: "argument 'n' given more than once",
            covered: "n: 2",
        },
        Reject {
            name: "missing argument",
            src: "function f(n: Int, m: Int): Int { n + m };\nf(n: 1)",
            kind: Structure,
            message: "missing argument 'm' for function 'f'",
            covered: "f(n: 1)",
        },
        Reject {
            name: "argument checked against its own parameter, not its position",
            src: "function f(n: Int, s: Str): Int { n };\nf(s: 'a', n: 'b')",
            kind: TypeCheck,
            message: "type mismatch for argument 'n' of function 'f': expected Int, got Str",
            covered: "'b'",
        },
        Reject {
            name: "method by dot syntax",
            src: "function Str.pad(n: Int): Str { self };\n'a'.pad(m: 1)",
            kind: Name,
            message: "no parameter named 'm' in method 'pad'; parameters are n",
            covered: "m: 1",
        },
        Reject {
            name: "method by UFCS",
            src: "function Str.pad(n: Int): Str { self };\npad(self: 'a')",
            kind: Structure,
            message: "missing argument 'n' for method 'pad'",
            covered: "pad(self: 'a')",
        },
        Reject {
            name: "UFCS needs the receiver named self",
            src: "function Str.pad(n: Int): Str { self };\npad(n: 1)",
            kind: Name,
            message: "use of undeclared or not yet declared function 'pad'",
            covered: "pad(n: 1)",
        },
        Reject {
            name: "struct literal unknown field",
            src: "type P = struct (x: Int, y: Int);\nlet p = P(x: 1, y: 2, z: 3)",
            kind: Name,
            message: "struct 'P' has no field named 'z'",
            covered: "z: 3",
        },
        Reject {
            name: "struct literal missing field",
            src: "type P = struct (x: Int, y: Int);\nlet p = P(x: 1)",
            kind: Structure,
            message: "missing field 'y' for struct 'P'",
            covered: "P(x: 1)",
        },
        Reject {
            name: "function value: missing labeled argument",
            src: "let f: Fn(left: Int, right: Int): Int = Lambda (left: Int, right: Int): Int { left + right };\nf(left: 1)",
            kind: Structure,
            message: "missing argument 'right' for function value 'f' of type Fn(left: Int, right: Int): Int",
            covered: "f(left: 1)",
        },
        Reject {
            name: "function value: wrong type by label",
            src: "let f: Fn(value: Int): Int = Lambda (value: Int): Int { value };\nf(value: 'x')",
            kind: TypeCheck,
            message: "type mismatch for argument 'value' of function value 'f' of type Fn(value: Int): Int: expected Int, got Str",
            covered: "'x'",
        },
        Reject {
            name: "function value: unknown label",
            src: "let f: Fn(value: Int): Int = Lambda (value: Int): Int { value };\nf(other: 1)",
            kind: Name,
            message: "no parameter named 'other' in function value 'f' of type Fn(value: Int): Int; parameters are value",
            covered: "other: 1",
        },
        Reject {
            name: "function labels are part of the type contract",
            src: "function f(x: Int): Int { x };\nlet g: Fn(value: Int): Int = f",
            kind: TypeCheck,
            message: "type annotation mismatch for 'g': expected Fn(value: Int): Int, got Fn(x: Int): Int",
            covered: "f",
        },
        Reject {
            name: "function type labels must be unique",
            src: "let h: Fn(x: Int, x: Int): Int = Lambda(x: Int, y: Int): Int { x + y }",
            kind: Structure,
            message: "function type label 'x' appears more than once",
            covered: "x: Int",
        },
        Reject {
            name: "explicit self parameter",
            src: "function Str.double(self: Str): Str { self }",
            kind: Structure,
            message: "`self` is implicit in a method",
            covered: "self: Str",
        },
    ]);
}

#[test]
fn keyword_arguments_bind_in_any_order() {
    check_accepts(&[
        (
            "reordered arguments",
            "function f(n: Int, m: Int): Int { n - m };\noutput(f(m: 1, n: 5))",
        ),
        (
            "method and UFCS with arguments",
            "function Str.pad(n: Int): Str { self };\noutput('a'.pad(n: 1), pad(self: 'a', n: 2))",
        ),
        (
            "function value binds reordered labels",
            "let f: Fn(left: Int, right: Int): Int = Lambda (left: Int, right: Int): Int { left - right };\noutput(f(right: 1, left: 5))",
        ),
        (
            "struct literal in any field order",
            "type P = struct (x: Int, y: Str);\nlet p = P(y: 'b', x: 1);\noutput(p.x)",
        ),
    ]);
}

// ----------------------------------------------------------------------------
// Unit is a real type (F-3)
// ----------------------------------------------------------------------------

#[test]
fn unit_values_are_rejected_where_a_value_is_needed() {
    check_rejects(&[
        Reject {
            name: "if without else used as a value",
            src: "let a = if true { 1 }",
            kind: TypeCheck,
            message: "an `if` without `else` cannot produce a value; add an `else` branch",
            covered: "if true { 1 }",
        },
        Reject {
            name: "let of output",
            src: "let b = output(1)",
            kind: TypeCheck,
            message: "cannot bind a value of type Unit to 'b'",
            covered: "output(1)",
        },
        Reject {
            name: "let of assignment",
            src: "let var c = 1;\nlet d = (c := 2)",
            kind: TypeCheck,
            message: "cannot bind a value of type Unit to 'd'",
            covered: "c := 2",
        },
        Reject {
            name: "unit call argument",
            src: "function f(n: Int): Int { n };\nf(n: output(1))",
            kind: TypeCheck,
            message: "argument 'n' of function 'f' has no value (type Unit)",
            covered: "output(1)",
        },
        Reject {
            name: "unit list element",
            src: "let e = [output(1)]",
            kind: TypeCheck,
            message: "a list element cannot be a value of type Unit",
            covered: "output(1)",
        },
        Reject {
            name: "unit map value",
            src: "let m = #{1: output(1)}",
            kind: TypeCheck,
            message: "a map value cannot be a value of type Unit",
            covered: "output(1)",
        },
        Reject {
            name: "unit struct field",
            src: "type P = struct (x: Int);\nlet p = P(x: output(1))",
            kind: TypeCheck,
            message: "field 'x' of struct 'P' has no value (type Unit)",
            covered: "output(1)",
        },
        Reject {
            name: "unit body for Int function",
            src: "function g(): Int { output(1) }",
            kind: TypeCheck,
            message:
                "function body type does not match the declared return type: expected Int, got Unit",
            covered: "output(1)",
        },
        Reject {
            name: "Int body for Unit function",
            src: "function h(): Unit { 1 }",
            kind: TypeCheck,
            message:
                "function body type does not match the declared return type: expected Unit, got Int",
            covered: "1",
        },
        Reject {
            name: "output of unit",
            src: "output(output(1))",
            kind: TypeCheck,
            message: "cannot output a value of type Unit",
            covered: "output(1)",
        },
        Reject {
            name: "unit operand",
            src: "let var c = 1;\nlet x = (c := 2) + 1",
            kind: TypeCheck,
            message: "cannot apply `+` to a value of type Unit",
            covered: "c := 2",
        },
    ]);
}

#[test]
fn unit_is_accepted_where_no_value_is_needed() {
    check_accepts(&[
        (
            "statements of type Unit",
            "function ok(): Unit { output(1) };\nif true { output('ok') };\nwhile false { output(1) };\nlet var i = 0;\ni := 1;\nok()",
        ),
        (
            "if without else whose branch is a statement",
            "let var i = 0;\nif i = 0 { i := 1 };\noutput(i)",
        ),
        (
            "empty block",
            "let x = 1;\n{};\noutput(x)",
        ),
    ]);
}

// ----------------------------------------------------------------------------
// Built-in method arguments (F-4)
// ----------------------------------------------------------------------------

#[test]
fn builtin_method_arguments_are_checked() {
    check_rejects(&[
        // String methods
        Reject {
            name: "upper takes no arguments",
            src: "'a'.upper(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'upper'; it takes no arguments",
            covered: "x: 1",
        },
        Reject {
            name: "lower takes no arguments",
            src: "'a'.lower(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'lower'",
            covered: "x: 1",
        },
        Reject {
            name: "substring start type",
            src: "'abc'.substring(start: 'a', end: 2)",
            kind: TypeCheck,
            message: "type mismatch for argument 'start' of method 'substring': expected Int, got Str",
            covered: "'a'",
        },
        Reject {
            name: "substring missing end",
            src: "'abc'.substring(start: 0)",
            kind: Structure,
            message: "missing argument 'end' for method 'substring'",
            covered: "'abc'.substring(start: 0)",
        },
        Reject {
            name: "contains parameter name",
            src: "'abc'.contains(sub: 'a')",
            kind: Name,
            message: "no parameter named 'sub' in method 'contains'; parameters are substring",
            covered: "sub: 'a'",
        },
        Reject {
            name: "trim takes no arguments",
            src: "' a '.trim(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'trim'",
            covered: "x: 1",
        },
        Reject {
            name: "split delimiter type",
            src: "'a,b'.split(delimiter: 1)",
            kind: TypeCheck,
            message: "type mismatch for argument 'delimiter' of method 'split': expected Str, got Int",
            covered: "1",
        },
        Reject {
            name: "replace new type",
            src: "'abc'.replace(old: 'a', new: 1)",
            kind: TypeCheck,
            message: "type mismatch for argument 'new' of method 'replace': expected Str, got Int",
            covered: "1",
        },
        Reject {
            name: "starts_with prefix type",
            src: "'abc'.starts_with(prefix: true)",
            kind: TypeCheck,
            message: "type mismatch for argument 'prefix' of method 'starts_with': expected Str, got Bool",
            covered: "true",
        },
        Reject {
            name: "ends_with parameter name",
            src: "'abc'.ends_with(prefix: 'c')",
            kind: Name,
            message: "no parameter named 'prefix' in method 'ends_with'; parameters are suffix",
            covered: "prefix: 'c'",
        },
        Reject {
            name: "Str is_empty takes no arguments",
            src: "''.is_empty(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'is_empty'",
            covered: "x: 1",
        },
        // List methods
        Reject {
            name: "first takes no arguments",
            src: "[1].first(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'first'",
            covered: "x: 1",
        },
        Reject {
            name: "last takes no arguments",
            src: "[1].last(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'last'",
            covered: "x: 1",
        },
        Reject {
            name: "List contains item type",
            src: "let xs = [1, 2];\nxs.contains(item: 'a')",
            kind: TypeCheck,
            message: "type mismatch for argument 'item' of method 'contains': expected Int, got Str",
            covered: "'a'",
        },
        Reject {
            name: "slice end type",
            src: "[1, 2].slice(start: 0, end: 'b')",
            kind: TypeCheck,
            message: "type mismatch for argument 'end' of method 'slice': expected Int, got Str",
            covered: "'b'",
        },
        Reject {
            name: "reverse takes no arguments",
            src: "[1].reverse(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'reverse'",
            covered: "x: 1",
        },
        Reject {
            name: "join needs a List of Str",
            src: "let xs = [1, 2];\nxs.join(separator: ',')",
            kind: TypeCheck,
            message: "join() requires a List of Str, got List of Int",
            covered: "xs",
        },
        Reject {
            name: "join separator type",
            src: "['a'].join(separator: 1)",
            kind: TypeCheck,
            message: "type mismatch for argument 'separator' of method 'join': expected Str, got Int",
            covered: "1",
        },
        Reject {
            name: "List is_empty takes no arguments",
            src: "[1].is_empty(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'is_empty'",
            covered: "x: 1",
        },
        // Map methods
        Reject {
            name: "keys takes no arguments",
            src: "#{'a': 1}.keys(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'keys'",
            covered: "x: 1",
        },
        Reject {
            name: "values takes no arguments",
            src: "#{'a': 1}.values(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'values'",
            covered: "x: 1",
        },
        Reject {
            name: "contains_key key type",
            src: "let m = #{'a': 1};\nm.contains_key(key: 1)",
            kind: TypeCheck,
            message: "type mismatch for argument 'key' of method 'contains_key': expected Str, got Int",
            covered: "1",
        },
        Reject {
            name: "Map is_empty takes no arguments",
            src: "#{'a': 1}.is_empty(x: 1)",
            kind: Name,
            message: "no parameter named 'x' in method 'is_empty'",
            covered: "x: 1",
        },
        // UFCS goes through the same checks.
        Reject {
            name: "UFCS contains item type",
            src: "let xs = [1, 2];\ncontains(self: xs, item: 'a')",
            kind: TypeCheck,
            message: "type mismatch for argument 'item' of method 'contains': expected Int, got Str",
            covered: "'a'",
        },
        Reject {
            name: "result of first carries the element type",
            src: "let xs = [1, 2];\nxs.first().upper()",
            kind: Name,
            message: "no method 'upper' on type Int; a method 'upper' exists on type Str",
            covered: "xs.first().upper()",
        },
    ]);
}

#[test]
fn builtin_methods_accept_correct_arguments_and_carry_element_types() {
    check_accepts(&[
        (
            "every string method",
            "let s = 'Hello World';\noutput(s.upper(), s.lower(), s.substring(start: 0, end: 5), s.contains(substring: 'o'), s.trim(), s.split(delimiter: ' '), s.replace(old: 'o', new: '0'), s.starts_with(prefix: 'H'), s.ends_with(suffix: 'd'), s.is_empty())",
        ),
        (
            "every list method",
            "let xs = [3, 1, 2];\nlet names = ['a', 'b'];\noutput(xs.first() + xs.last(), xs.contains(item: 1), xs.slice(start: 0, end: 1), xs.reverse(), names.join(separator: ','), xs.is_empty())",
        ),
        (
            "every map method",
            "let m = #{'a': 1, 'b': 2};\noutput(m.keys(), m.values(), m.contains_key(key: 'a'), m.is_empty())",
        ),
        (
            "keys and values carry their element types",
            "let m = #{'a': 1};\noutput(m.keys().first().upper(), m.values().first() + 1)",
        ),
        (
            "UFCS forms",
            "let xs = [1, 2];\nlet m = #{'a': 1};\noutput(first(self: xs) + 1, upper(self: 'a'), keys(self: m).first().upper(), contains(self: xs, item: 2))",
        ),
    ]);
}

// ----------------------------------------------------------------------------
// Type aliases (F-7), nominal structs (F-9), name collisions (F-10),
// scope chain (F-11), definition validation (F-18, F-19)
// ----------------------------------------------------------------------------

#[test]
fn aliases_are_accepted_in_every_position() {
    check_accepts(&[
        (
            "aliases everywhere",
            "type Name = Str;\ntype Names = List of Name;\ntype Ages = Map of Name to Int;\ntype Flag = Bool;\n\
             let n: Name = 'bob';\nlet ns: Names = ['a', 'b'];\nlet ages: Ages = #{'bob': 3};\nlet flag: Flag = true;\n\
             output(ns[0].upper(), ages[n], n = 'bob', n <> 'c');\n\
             if flag { output(1) } else { output(2) };\nwhile not flag { output(0) };\n\
             let var m: Name = 'x';\nm := n;\n\
             let lst = [n, 'plain'];\nlet mp = #{'k': n, 'j': 'plain'};\n\
             function Name.shout(): Name { self.upper() };\n\
             output(n.shout().shout(), shout(self: n), len(ns));\n\
             type Q = struct (name: Name);\nlet q = Q(name: 'x');\noutput(q.name.shout())",
        ),
        (
            "three-level chain with forward references",
            "type A = B;\ntype B = C;\ntype C = Int;\nlet x: A = 5;\nlet y: Int = x + 1;\nlet z: A = y;\noutput(x < 2, z)",
        ),
        (
            "alias element type survives a built-in",
            "type Name = Str;\nfunction Name.shout(): Name { self.upper() };\nlet ns: List of Name = ['a'];\noutput(ns.first().shout(), ns.reverse().last().shout())",
        ),
        (
            "method declared on an alias chains",
            "type Temp = Flt;\nfunction Temp.double(): Temp { self * 2.0 };\nfunction Temp.add_ten(): Temp { self + 10.0 };\nlet t: Temp = 1.5;\noutput(t.double().add_ten())",
        ),
    ]);
}

#[test]
fn alias_rules_are_enforced() {
    check_rejects(&[
        Reject {
            name: "alias cycle",
            src: "type A = B;\ntype B = A;\nlet x: A = 1",
            kind: TypeCheck,
            message: "type alias cycle: A -> B -> A",
            covered: "type A = B",
        },
        Reject {
            name: "alias index receiver keeps its index rule",
            src: "type Names = List of Str;\nlet ns: Names = ['a'];\nns['x']",
            kind: TypeCheck,
            message: "List index must be of type Int",
            covered: "'x'",
        },
        Reject {
            name: "alias condition",
            src: "type Flag = Int;\nlet f: Flag = 1;\nif f { output(1) }",
            kind: TypeCheck,
            message: "If condition must be boolean, got Flag",
            covered: "f",
        },
        Reject {
            name: "alias under not",
            src: "type Flag = Int;\nlet f: Flag = 1;\noutput(not f)",
            kind: TypeCheck,
            message: "Not operator requires boolean operand, got Flag",
            covered: "not f",
        },
        Reject {
            name: "alias assignment value",
            src: "type Name = Str;\nlet var n: Name = 'a';\nn := 1",
            kind: TypeCheck,
            message: "cannot assign to 'n': expected Name, got Int",
            covered: "1",
        },
        Reject {
            name: "alias list element",
            src: "type Name = Str;\nlet n: Name = 'a';\nlet l = [n, 1]",
            kind: TypeCheck,
            message: "List elements must have compatible types: expected Name, got Int",
            covered: "1",
        },
        Reject {
            name: "alias ordering operand",
            src: "type Name = Str;\nlet n: Name = 'a';\noutput(n < 'b')",
            kind: TypeCheck,
            message:
                "Cannot compare Name and Str with `<`; ordering is defined for Int and Flt only",
            covered: "n < 'b'",
        },
        Reject {
            name: "alias method on the raw underlying type",
            src: "type Name = Str;\nfunction Name.shout(): Name { self.upper() };\n'raw'.shout()",
            kind: Name,
            message: "no method 'shout' on type Str; a method 'shout' exists on type Name",
            covered: "'raw'.shout()",
        },
        Reject {
            name: "alias struct field",
            src: "type Name = Str;\ntype Q = struct (name: Name);\nlet q = Q(name: 1)",
            kind: TypeCheck,
            message: "type mismatch for field 'name' of struct 'Q': expected Name, got Int",
            covered: "1",
        },
        Reject {
            name: "unknown type in a let",
            src: "let x: Nope = 1",
            kind: Name,
            message: "Unknown type: Nope",
            covered: "let x: Nope = 1",
        },
    ]);
}

#[test]
fn alias_cycle_is_reported_once() {
    let errs = errors("type A = B;\ntype B = A;\nlet x: A = 1;\nlet y: B = 2;\noutput(x, y)");
    assert_eq!(errs.len(), 1, "{errs:?}");
}

#[test]
fn structs_are_nominal_and_names_are_unique() {
    check_rejects(&[
        Reject {
            name: "same fields, different struct",
            src: "type P = struct (x: Int);\ntype Q = struct (x: Int);\nlet p: P = Q(x: 1)",
            kind: TypeCheck,
            message: "type annotation mismatch for 'p': expected P, got Q",
            covered: "Q(x: 1)",
        },
        Reject {
            name: "type after function of the same name",
            src: "function f(): Int { 1 };\ntype f = Int",
            kind: Name,
            message: "type 'f' has the same name as function 'f'",
            covered: "type f = Int",
        },
        Reject {
            name: "function after type of the same name",
            src: "type P = struct (x: Int);\nfunction P(): Int { 1 }",
            kind: Name,
            message: "function 'P' has the same name as type 'P'",
            covered: "function P",
        },
        Reject {
            name: "type in a sibling scope is not visible",
            src: "{ type Inner = Int; let i: Inner = 1; output(i) };\nlet j: Inner = 2",
            kind: Name,
            message: "Unknown type: Inner",
            covered: "let j: Inner = 2",
        },
        Reject {
            name: "duplicate field in a definition",
            src: "type D = struct (x: Int, x: Str)",
            kind: Structure,
            message: "field 'x' declared more than once in struct 'D'",
            covered: "x: Str",
        },
        Reject {
            name: "duplicate field in a literal",
            src: "type P = struct (x: Int, y: Int);\nlet p = P(x: 1, x: 2)",
            kind: Structure,
            message: "field 'x' given more than once",
            covered: "x: 2",
        },
        Reject {
            name: "unknown element type in an alias definition",
            src: "type C = List of Nope",
            kind: Name,
            message: "Unknown type: Nope",
            covered: "type C = List of Nope",
        },
        Reject {
            name: "unknown field type in a struct definition",
            src: "type E = struct (f: Nope)",
            kind: Name,
            message: "Unknown type: Nope",
            covered: "f: Nope",
        },
        Reject {
            name: "unknown field",
            src: "type P = struct (x: Int);\nlet p = P(x: 1);\noutput(p.y)",
            kind: Name,
            message: "struct 'P' has no field 'y'",
            covered: "p.y",
        },
    ]);
}

#[test]
fn structs_and_nested_types_are_accepted() {
    check_accepts(&[
        (
            "struct with methods, field access and reference equality",
            "type Person = struct (name: Str, age: Int);\nfunction Person.greet(): Str { 'hi ' + self.name };\n\
             let p = Person(name: 'Al', age: 3);\nlet var q = p;\nq.age := 4;\noutput(p.greet(), greet(self: q), q.age, p = q, p <> q)",
        ),
        (
            "types defined in a block are visible in that block",
            "{\n  type Point = struct (x: Int, y: Int);\n  type Points = List of Point;\n  let ps: Points = [Point(x: 1, y: 2)];\n  output(ps.first().x)\n}",
        ),
        (
            "equality is structural for every type, ordering numeric only",
            "let a = [1] = [1];\nlet b = #{1: 2} <> #{1: 3};\nlet c = (1..2) = (1..2);\nlet d = 1 <= 2.5;\noutput(a, b, c, d)",
        ),
    ]);
}

#[test]
fn ordering_is_numeric_only() {
    check_rejects(&[Reject {
        name: "list ordering",
        src: "output([1] < [2])",
        kind: TypeCheck,
        message: "Cannot compare List of Int and List of Int with `<`; ordering is defined for Int and Flt only",
        covered: "[1] < [2]",
    }]);
}

// ----------------------------------------------------------------------------
// Closures capture only immutable bindings
// ----------------------------------------------------------------------------

#[test]
fn closures_cannot_capture_mutable_bindings() {
    const MSG: &str =
        "cannot capture mutable variable 'count' in a closure; copy it into an immutable `let` first";
    check_rejects(&[
        Reject {
            name: "named function reads a let var",
            src: "let var count = 1;\nfunction f(): Int { count + 1 }",
            kind: TypeCheck,
            message: MSG,
            covered: "count",
        },
        Reject {
            name: "named function assigns a let var",
            src: "let var count = 1;\nfunction f(): Int { count := 2; 0 }",
            kind: TypeCheck,
            message: MSG,
            covered: "count := 2",
        },
        Reject {
            name: "lambda value reads a let var",
            src: "let var count = 1;\nlet l = Lambda (): Int { count }",
            kind: TypeCheck,
            message: MSG,
            covered: "count",
        },
        Reject {
            name: "inner lambda captures a cpy parameter",
            src:
                "function h(cpy count: Int): Int { let inner = Lambda (): Int { count }; inner() }",
            kind: TypeCheck,
            message: MSG,
            covered: "count",
        },
        Reject {
            name: "nested block inside the closure is still a capture",
            src: "let var count = 1;\nfunction f(): Int { { count } }",
            kind: TypeCheck,
            message: MSG,
            covered: "count",
        },
    ]);
}

#[test]
fn closures_capture_immutable_bindings_and_own_locals_freely() {
    check_accepts(&[
        (
            "immutable captures",
            "let start = 100;\nfunction counter(n: Int): Int { n + start };\n\
             function use_counter(x: Int): Int { counter(n: x) };\n\
             let bump = Lambda (n: Int): Int { n + start };\noutput(counter(n: 5), use_counter(x: 7), bump(n: 1))",
        ),
        (
            "own mutable locals, cpy parameters and loops are not captures",
            "function loop(cpy n: Int): Int { let var i = 0; while i < n { i := i + 1; n := n - 1 }; { i + n } };\n\
             let var top = 0;\n{ top := 1 };\nwhile top < 2 { top := top + 1 };\noutput(loop(n: 3), top)",
        ),
        (
            "copy a mutable binding into an immutable let first",
            "let var count = 1;\nlet snapshot = count;\nfunction f(): Int { snapshot + 1 };\noutput(f())",
        ),
    ]);
}

// ----------------------------------------------------------------------------
// Error accumulation (F-17) and messages (F-15)
// ----------------------------------------------------------------------------

#[test]
fn independent_errors_are_all_reported_in_source_order() {
    let src = "let a = 'x' + 1;\nlet b = bogus;\nlet c = 1;\noutput(c);\nlet d = if c { 1 } else { 2 };\noutput(b, a)";
    let errs = errors(src);
    let summary: Vec<(String, &str)> = errs
        .iter()
        .map(|e| (e.message().to_string(), covered(src, e)))
        .collect();
    assert_eq!(
        summary,
        vec![
            (
                "type mismatch in binary operation `+`: Str and Int".to_string(),
                "'x' + 1"
            ),
            (
                "use of undeclared or not yet declared variable 'bogus'".to_string(),
                "bogus"
            ),
            ("If condition must be boolean, got Int".to_string(), "c"),
        ],
        "uses of the failed bindings a and b must not add errors"
    );
    let starts: Vec<usize> = errs.iter().map(|e| e.span().start()).collect();
    let mut sorted = starts.clone();
    sorted.sort_unstable();
    assert_eq!(starts, sorted);
}

#[test]
fn checking_continues_inside_function_bodies_and_blocks() {
    let src = "function f(): Int { let y = 'a' + 1; let z = 'q' + 2; 3 };\n{ let p = true + 1; let q = 1 };\noutput(f())";
    let errs = errors(src);
    let spans: Vec<&str> = errs.iter().map(|e| covered(src, e)).collect();
    assert_eq!(spans, vec!["'a' + 1", "'q' + 2", "true + 1"]);
}

#[test]
fn hoisted_type_errors_are_still_in_source_order() {
    let src = "let a = 'x' + 1;\ntype T = List of Nope;\nlet b: Int = 'y'";
    let errs = errors(src);
    let spans: Vec<&str> = errs.iter().map(|e| covered(src, e)).collect();
    assert_eq!(spans, vec!["'x' + 1", "type T = List of Nope", "'y'"]);
}

#[test]
fn messages_render_types_in_lift_syntax() {
    check_rejects(&[
        Reject {
            name: "list",
            src: "let a: List of Str = [1]",
            kind: TypeCheck,
            message: "expected List of Str, got List of Int",
            covered: "[1]",
        },
        Reject {
            name: "map",
            src: "let b: Map of Str to Int = #{'a': 'b'}",
            kind: TypeCheck,
            message: "expected Map of Str to Int, got Map of Str to Str",
            covered: "#{'a': 'b'}",
        },
        Reject {
            name: "function type",
            src: "let c: Fn(value: Int): Int = 5",
            kind: TypeCheck,
            message: "expected Fn(value: Int): Int, got Int",
            covered: "5",
        },
        Reject {
            name: "range",
            src: "let d: Range = 1",
            kind: TypeCheck,
            message: "expected Range, got Int",
            covered: "1",
        },
        Reject {
            name: "a real mismatch is reported, not 'cannot infer'",
            src: "let x = 'a' + 1",
            kind: TypeCheck,
            message: "type mismatch in binary operation `+`: Str and Int",
            covered: "'a' + 1",
        },
        Reject {
            name: "empty collection needs an annotation",
            src: "let x = []",
            kind: TypeCheck,
            message: "Cannot infer type for 'x': an empty list needs a type annotation",
            covered: "[]",
        },
        Reject {
            name: "if branch mismatch points at the else value",
            src: "let z = if true { 42 } else { 'string' }",
            kind: TypeCheck,
            message: "If branches must have compatible types: expected Int, got Str",
            covered: "'string'",
        },
    ]);
}

#[test]
fn types_display_in_lift_syntax() {
    let fn_type = DataType::Fn {
        params: vec![
            lift_lang::syntax::FnTypeParam {
                name: "left".into(),
                data_type: DataType::Int,
                span: lift_lang::syntax::Span::NONE,
            },
            lift_lang::syntax::FnTypeParam {
                name: "right".into(),
                data_type: DataType::Str,
                span: lift_lang::syntax::Span::NONE,
            },
        ],
        return_type: Box::new(DataType::Bool),
    };
    assert_eq!(fn_type.to_string(), "Fn(left: Int, right: Str): Bool");
    let map = DataType::Map {
        key_type: Box::new(DataType::Str),
        value_type: Box::new(DataType::List {
            element_type: Box::new(DataType::TypeRef("Name".to_string())),
        }),
    };
    assert_eq!(map.to_string(), "Map of Str to List of Name");
    assert_eq!(DataType::Unit.to_string(), "Unit");
    assert_eq!(DataType::Range.to_string(), "Range");
}

// ----------------------------------------------------------------------------
// The symbol table holds the checked types (F-8)
// ----------------------------------------------------------------------------

#[test]
fn checked_types_are_recorded_for_variables_and_functions() {
    let src = "let x = 5;\nlet s = 'a'.upper();\nlet xs = [1, 2];\nlet m = #{'k': 1.5};\n\
               function f(n: Int): Str { 'a' };\nlet g = f;\nlet r = m.keys();";
    let (result, symbols, ast) = prepare(src);
    result.unwrap();

    let type_of = |name: &str| {
        let index = symbols
            .find_index_reachable_from(name, 0)
            .unwrap_or_else(|| panic!("{name} not declared"));
        symbols.get_symbol_type(&index).unwrap()
    };
    let list_of = |t: DataType| DataType::List {
        element_type: Box::new(t),
    };
    let f_type = DataType::Fn {
        params: vec![lift_lang::syntax::FnTypeParam {
            name: "n".into(),
            data_type: DataType::Int,
            span: lift_lang::syntax::Span::NONE,
        }],
        return_type: Box::new(DataType::Str),
    };
    assert_eq!(type_of("x"), DataType::Int);
    assert_eq!(type_of("s"), DataType::Str);
    assert_eq!(type_of("xs"), list_of(DataType::Int));
    assert_eq!(
        type_of("m"),
        DataType::Map {
            key_type: Box::new(DataType::Str),
            value_type: Box::new(DataType::Flt),
        }
    );
    assert_eq!(type_of("f"), f_type);
    assert_eq!(type_of("g"), f_type);
    assert_eq!(type_of("r"), list_of(DataType::Str));
    assert!(symbols.unresolved_symbols().is_empty());

    // The AST nodes carry the same types, and the read-only view agrees.
    let Expr::Program { body, .. } = &ast else {
        panic!("not a program");
    };
    for stmt in body {
        if let Expr::Let {
            var_name,
            data_type,
            value,
            ..
        } = stmt
        {
            assert_eq!(*data_type, type_of(var_name), "node type of {var_name}");
            assert_eq!(
                determine_type_with_symbols(value, &symbols, 0),
                Some(type_of(var_name)),
                "re-derived type of {var_name}"
            );
        }
    }
}

#[test]
fn function_symbols_type_check_as_values_and_recursively() {
    check_accepts(&[
        (
            "function as a value",
            "function f(value: Int): Int { value + 1 };\nlet g = f;\nfunction apply(h: Fn(value: Int): Int, x: Int): Int { h(value: x) };\noutput(apply(h: g, x: 1), apply(h: f, x: 2), g(value: 3))",
        ),
        (
            "recursive call result is typed",
            "function fact(n: Int): Int { if n <= 1 { 1 } else { let r = fact(n: n - 1); n * r } };\noutput(fact(n: 5))",
        ),
    ]);
    check_rejects(&[Reject {
        name: "a non-function variable cannot be called",
        src: "let x = 1;\nx(n: 1)",
        kind: TypeCheck,
        message: "'x' is not a function; it has type Int",
        covered: "x(n: 1)",
    }]);
}

// ----------------------------------------------------------------------------
// REPL support: checkpoint / rollback around a failed statement
// ----------------------------------------------------------------------------

#[test]
fn rollback_undoes_a_failed_statement() {
    let parser = grammar::ProgramParser::new();
    let mut symbols = SymbolTable::new();

    let mut first = parser.parse("let x = 5").unwrap();
    first.prepare(&mut symbols).unwrap();

    let checkpoint = symbols.checkpoint();
    let mut failed = parser.parse("let y = bogus").unwrap();
    assert!(failed.prepare(&mut symbols).is_err());
    // The failed statement left a placeholder for `y` behind ...
    assert!(symbols.find_index_reachable_from("y", 0).is_some());
    symbols.rollback(checkpoint);
    // ... which rollback removed, while `x` survives.
    assert!(symbols.find_index_reachable_from("y", 0).is_none());
    assert!(symbols.find_index_reachable_from("x", 0).is_some());

    let mut retry = parser.parse("let y = x + 1").unwrap();
    retry.prepare(&mut symbols).unwrap();
    let y = symbols.find_index_reachable_from("y", 0).unwrap();
    assert_eq!(symbols.get_symbol_type(&y), Some(DataType::Int));
}
