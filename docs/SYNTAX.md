# Lift Language Syntax Reference (BNF)

A formal description of Lift's syntax, derived from the LALRPOP grammar in
`src/grammar.lalrpop`, which is the authoritative definition. The meaning of
the constructs is fixed in [SEMANTICS.md](SEMANTICS.md).

## Notation

- `<name>` — non-terminal
- `"text"` — terminal (literal text)
- `|` — alternative
- `[ ]` — optional (zero or one)
- `{ }` — repetition (zero or more)
- `( )` — grouping
- `/* … */` — explanatory comment

---

## Program structure

```bnf
<program> ::= [ <statement> { ";" <statement> } [ ";" ] ]

<statement> ::= <block>
              | <type-definition>
              | <output-call>
              | <len-call>
              | <if-expression>
              | <while-loop>
              | <for-loop>
              | <match-expression>
              | <let-binding>
              | <function-definition>
              | <lambda>
              | <assignment>
              | <expression>
```

Semicolons **separate** statements. A trailing `;` is allowed; two in a row
are not. A program may be empty. The value of a program or block is the value
of its last statement; a trailing `;` makes it `Unit`.

Every alternative of `<statement>` is an expression in the sense that it has
a value (possibly `Unit`) and can be bound with `let`, passed as an argument,
or placed in a list. But only `<expression>` (the operator grammar below) can
appear *bare* as an operand of an operator: to use `if`, `while`, `let`,
`output`, `len`, `Lambda`, a block or a definition as an operand, parenthesise
it — `1 + (if c { 1 } else { 2 })`, `i < (len(xs))`.

```bnf
<block> ::= "{" [ <statement> { ";" <statement> } [ ";" ] ] "}"
```

---

## Types

```bnf
<type> ::= "Int" | "Flt" | "Str" | "Bool" | "Unit" | "Range"
         | "List" "of" <type>
         | "Set" "of" <type>
         | "Int" "in" "(" <expression> ")"
         | "Map" "of" <type> "to" <type>
         | "Fn" "(" [ <fn-type-parameter> { "," <fn-type-parameter> } ] ")" ":" <type>
         | <identifier>                      /* a struct, enum or alias name */

<type-definition> ::= "type" <identifier> "=" <type>
                    | "type" <identifier> "=" "struct" "(" [ <parameter> { "," <parameter> } ] ")"
                    | "type" <identifier> "=" "enum" "(" <enum-variant> { "," <enum-variant> } ")"

<enum-variant> ::= <identifier> "(" [ <parameter> { "," <parameter> } ] ")"
<fn-type-parameter> ::= <identifier> ":" <type>
```

`type Name = T` declares an alias; `type Name = struct(...)` declares a
nominal product type, and `type Name = enum(...)` a nominal sum type. Structs
or enums declared separately are different types even when their shapes
match. Map key types are restricted to `Int`, `Str` and `Bool` by
the checker. A `Range` value is written with `..` (below) and has type
`Range`. Function types retain their call labels, as in
`Fn(left: Int, right: Str): Bool`. Labels are part of compatibility, not only
documentation: a function with labels `(x, y)` does not satisfy this type.

`Set of T` currently supports Int, Str, Bool and their aliases/constraints.
`Int in (e)` requires a statically known integer domain. See
[SETS_AND_CONSTRAINTS.md](SETS_AND_CONSTRAINTS.md) for the proof rules.

```lift
type Age = Int;
type Names = List of Str;
type Registry = Map of Str to Age;
type Point = struct(x: Int, y: Int);
type Result = enum(Ok(value: Int), Error(message: Str));
type Op = Fn(left: Int, right: Int): Int;
```

---

## Variables and assignment

```bnf
<let-binding> ::= "let" [ "var" ] <identifier> [ ":" <type> ] "=" <statement>

<assignment> ::= <identifier> ":=" <statement>                       /* variable */
               | <identifier> "." <identifier> ":=" <statement>      /* field of a struct variable */
```

`let` bindings are immutable; `let var` bindings may be reassigned with
`:=`, whose value is `Unit`. The grammar accepts any postfix expression
before the `.` of a field assignment, but the checker only allows a plain
variable (`p.x := 1`; `a.b.c := 1` and `f().x := 1` are errors), and the
variable must be a `let var`.

```lift
let x = 5;
let y: Flt = 2.5;
let var count = 0;
count := count + 1
```

---

## Control flow

```bnf
<if-expression> ::= "if" <expression> <block> [ <else-part> ]

<else-part> ::= "else" "if" <expression> <block> [ <else-part> ]
              | "else" <block>

<while-loop> ::= "while" <expression> <block>
<for-loop> ::= "for" <identifier> "in" <expression> <block>
<match-expression> ::= "match" <expression> "{" <match-arm> { "," <match-arm> } "}"
<match-arm> ::= <identifier> "(" [ <identifier> { "," <identifier> } ] ")" "=>" <statement>
```

The condition is an `<expression>` (an operator expression: it may not itself
be a bare `let`, `if`, block, etc.). `else if` is parsed as an `if` nested in
the `else`. An `if` without `else` has type `Unit`, and its branch must be
`Unit` too. `while` always has type `Unit`.

`for` traverses a List, Set, Range, or a Map's keys and has type Unit. The
source is evaluated once and the immutable binding is fresh each iteration.

`match` accepts an enum value and is itself an expression. It must contain
every variant exactly once. Bindings correspond positionally to the variant's
declared payload fields and are immutable within that arm.

```lift
type Result = enum(Ok(value: Int), Error(message: Str));
let result = Result.Ok(value: 42);
output(match result { Ok(n) => n, Error(message) => 0 })
```

```lift
let score = 85;  let ready = true;  let var i = 0;  let n = 3;
let grade = if score >= 90 { 'A' } else if score >= 80 { 'B' } else { 'C' };
if ready { output('go') };
while i < n { i := i + 1 };
output(grade, i)
```

```
'go'
'B' 3
```

---

## Functions

```bnf
<function-definition> ::= "function" <identifier> <signature> <block>
                        | "function" <type-name> "." <identifier> <signature> <block>   /* method */

<signature> ::= "(" [ <parameter> { "," <parameter> } ] ")" ":" <type>

<parameter> ::= [ "cpy" ] <identifier> ":" <type>

<lambda> ::= "Lambda" <signature> <block>

<type-name> ::= "Str" | "Int" | "Flt" | "Bool" | "List" | "Map" | "Range" | <identifier>
```

A method body uses `self` implicitly; declaring a `self` parameter is an
error. A method name must be an identifier, so it cannot be a reserved word
(`function Str.len()` does not parse). The return type is always written.
`cpy` marks a parameter whose binding is mutable inside the function.

```lift
function add(x: Int, y: Int): Int { x + y };
function Str.exclaim(): Str { self + '!' };
function increment(cpy x: Int): Int { x := x + 1; x };
let square = Lambda(n: Int): Int { n * n }
```

### Calls

```bnf
<call> ::= <postfix> "(" [ <keyword-arg> { "," <keyword-arg> } ] ")"

<keyword-arg> ::= <identifier> ":" <statement>
```

Every argument is written `name: value`. For a named function or method the
labels are matched to the parameters (unknown, duplicate and missing labels
are errors, order is free). Calls through an `Fn`-typed variable or parameter
use the labels stored in the function type as well. A call target
may be a function-valued expression: `xs[0](...)` and `f()(...)` work. The
same syntax builds a struct value when the identifier names a struct type;
the checker tells the two apart. Enum variants are constructed with a
qualified name: `Result.Ok(value: 1)` or `Option.None()`.

```lift
function add(x: Int, y: Int): Int { x + y };
type Point = struct(x: Int, y: Int);
let square = Lambda(n: Int): Int { n * n };
output(add(y: 3, x: 5), Point(x: 1, y: 2), square(n: 4))
```

```
8 Point { x: 1, y: 2 } 16
```

---

## Built-in functions

```bnf
<output-call> ::= "output" "(" [ <statement> { "," <statement> } ] ")"

<len-call> ::= "len" "(" <statement> ")"
```

`output` prints its arguments separated by single spaces (strings in single
quotes) followed by a newline, and has type `Unit`; `output()` prints an
empty line. `len` accepts a `Str` (characters), List, Map, Set or Range and has
type `Int`. Both are keywords, so they are statement-level forms — see the
note under *Program structure*.

---

## Expressions

The operator grammar, lowest precedence first.

```bnf
<expression> ::= <logic-or>

<logic-or>   ::= <logic-and> { "or" <logic-and> }
<logic-and>  ::= <logic-not> { "and" <logic-not> }
<logic-not>  ::= "not" <logic-not> | <equality>
<equality>   ::= <comparison> { ( "=" | "<>" ) <comparison> }
<comparison> ::= <set-union> { ( ">" | ">=" | "<" | "<=" | "in" | "not" "in" | "subset" ) <set-union> }
<set-union> ::= <set-intersection> { ( "union" | "difference" ) <set-intersection> }
<set-intersection> ::= <range> { "intersection" <range> }
<range>      ::= <arithmetic> [ ".." <arithmetic> ]
<arithmetic> ::= <term> { ( "+" | "-" ) <term> }
<term>       ::= <unary> { ( "*" | "/" ) <unary> }
<unary>      ::= "-" <unary> | "set" <unary> | <postfix>

<postfix> ::= <atom> { <postfix-op> }
<postfix-op> ::= "[" <statement> "]"                                   /* indexing */
               | "(" [ <keyword-arg> { "," <keyword-arg> } ] ")"       /* call */
               | "." <identifier> "(" [ <keyword-arg> { "," <keyword-arg> } ] ")"   /* method call */
               | "." <identifier>                                      /* field access */

<atom> ::= "(" <statement> ")"
         | <literal>
         | <list-literal>
         | <map-literal>
         | <identifier>
```

Notes:

- `not` sits **between** `and` and equality, so `not 1 = 1` parses as
  `not (1 = 1)`, and `not a and b` as `(not a) and b`.
- `..` is non-associative and its operands are arithmetic expressions:
  `1 + 2 .. 3 + 4` is `3..7`; `(1..2)..3` is a type error.
- Unary minus binds tighter than `*`: `-2 * 3` is `(-2) * 3`. A minus in
  front of a numeric literal is folded into the literal.
- Binary operators are left-associative: `10 - 2 - 3` is `5`.
- Parenthesising a `<statement>` is what lets statement-level forms appear
  inside expressions.

```lift
type Person = struct(name: Str);
let myList = [10, 20];  let myMap = #{'key': 'value'};  let person = Person(name: 'Ann');
output(myList[0], myMap['key'], 'hello'.upper().replace(old: 'E', new: '3'), person.name, (len(myList)) * 2)
```

```
10 'value' 'H3LLO' 'Ann' 4
```

---

## Literals

```bnf
<literal> ::= <int-literal> | <flt-literal> | <str-literal> | "true" | "false"

<int-literal> ::= <digit> { <digit> }                       /* must fit a signed 64-bit integer */
<flt-literal> ::= <digit> { <digit> } "." <digit> { <digit> } /* no exponent form */
<str-literal> ::= "'" { <str-char> } "'"
<str-char>    ::= any character except "'" and "\"
                | "\'" | "\\" | "\n" | "\t"
```

A string literal keeps everything between its quotes except that the four
escapes above stand for a quote, a backslash, a newline and a tab. Any other
backslash sequence is a parse error ("unknown escape sequence"). Strings are
UTF-8 and `len`/`substring` count characters. Negative numbers are written
with the unary minus.

```bnf
<list-literal> ::= "[" [ <statement> { "," <statement> } [ "," ] ] "]"

<map-literal>  ::= "#" "{" [ <map-pair> { "," <map-pair> } [ "," ] ] "}"
<map-pair>     ::= <map-key> ":" <statement>
<map-key>      ::= <int-literal> | <str-literal> | "true" | "false"
```

List and map literals (and argument and parameter lists) accept a trailing
comma. Map keys are literals only; a `Flt` key is a parse error. Empty
literals need a type annotation on the binding.

```lift
let nums = [1, 2, 3];
let empty: List of Int = [];
let ages = #{'Alice': 25, 'Bob': 30};
let flags = #{true: 'on', false: 'off'}
```

---

## Lexical elements

```bnf
<identifier> ::= ( <letter> | "_" ) { <letter> | <digit> | "_" }
<letter>     ::= "a" … "z" | "A" … "Z"                         /* ASCII only */
<digit>      ::= "0" … "9"

<line-comment>  ::= "//" { any character except newline }
<block-comment> ::= "/*" { any character } "*/"                /* not nested */
```

Whitespace and comments are skipped between tokens. Identifiers are matched
by `[a-zA-Z_][a-zA-Z0-9_]*`; `self` is an ordinary identifier that methods
bind implicitly.

### Reserved words

Every literal keyword of the grammar is reserved and cannot be used as an
identifier, a method name or a field name:

```
and     Bool    cpy     else    enum    false   Flt     Fn      function
if      Int     Lambda  len     let     List    Map     match   not
of      or      output  Range   Str     struct  to      true
type    Unit    var     while
Set     set     in      for     union   intersection  difference  subset
```

---

## Operator precedence

From lowest to highest:

| Level | Operators | Associativity |
|---|---|---|
| 1 | `:=` (assignment) | — (statement form) |
| 2 | `or` | left |
| 3 | `and` | left |
| 4 | `not` | prefix |
| 5 | `=` `<>` | left |
| 6 | `<` `<=` `>` `>=` `in` `not in` `subset` | left |
| 7 | `union` `difference` | left |
| 8 | `intersection` | left |
| 9 | `..` | none |
| 10 | `+` `-` | left |
| 11 | `*` `/` | left |
| 12 | unary `-`, `set` | prefix |
| 13 | `[ ]` `.field` `.method( )` `( )` | postfix |

---

## Complete example

```lift
// Type definitions
type Age = Int;
type Person = struct(name: Str, age: Age);

// A method on the struct and a function that uses it
function Person.greeting(): Str {
    'Hello, ' + self.name + '!'
};

function is_adult(person: Person): Bool {
    person.age >= 18
};

// Variables
let alice = Person(name: 'Alice', age: 30);
let var count = 0;

// Control flow: an if with a value, and one used as a statement
let status = if is_adult(person: alice) { 'adult' } else { 'minor' };
output(alice.greeting(), status);
if count = 0 { count := count + 1 };

// A while loop
while count < 3 {
    output(count);
    count := count + 1
};

// Collections and methods
let numbers = [1, 2, 3, 4, 5];
output(numbers.slice(start: 0, end: 3), numbers.reverse().first());

let config = #{'debug': true, 'verbose': false};
if config.contains_key(key: 'debug') {
    output('Debug mode enabled')
};

/* Ranges and lambdas */
let r = 1..(len(numbers));
let square = Lambda(n: Int): Int { n * n };
output(r, square(n: 6))
```

```
'Hello, Alice!' 'adult'
1
2
[1,2,3] 5
'Debug mode enabled'
1..5 36
```

---

## See also

- [SEMANTICS.md](SEMANTICS.md) — what the constructs mean; the rules both backends implement.
- [../CLAUDE.md](../CLAUDE.md) — concise language reference with the built-in method table.
- [../README.md](../README.md) — getting started.
