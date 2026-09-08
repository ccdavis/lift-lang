# Function parameter semantics

Parameters are immutable bindings unless marked `cpy`. The rules are the
same in the interpreter and the JIT; the section at the end says what each
backend does underneath.

## Regular parameters: immutable

```lift
function double(x: Int): Int {
    // x := x + 1;   would be a compile error
    x * 2
};
output(double(x: 21))
```

```
42
```

Assigning to a regular parameter is rejected at compile time:

```lift
function bad(x: Int): Int {
    x := x + 1;
    x
};
output(bad(x: 1))
```

```
Type check Error: line 2, col 5: Cannot assign to immutable variable 'x'. Use 'let var' to declare mutable variables.
```

(The message suggests `let var`; for a parameter the fix is `cpy`.)

## `cpy` parameters: a mutable binding

`cpy` before a parameter name makes the binding mutable inside the function.
The caller's variable is never affected, because a Lift value of any type
other than a struct is immutable and assignment only rebinds.

```lift
function increment(cpy x: Int): Int {
    x := x + 1;
    x
};

let value = 5;
let result = increment(x: value);
output(value, result)
```

```
5 6
```

```lift
function accumulate(cpy total: Int, value: Int): Int {
    total := total + value;
    total := total * 2;
    total
};
output(accumulate(total: 10, value: 5))
```

```
30
```

```lift
function append_suffix(cpy text: Str, suffix: Str): Str {
    text := text + suffix;
    text
};

let original = 'Hello';
let modified = append_suffix(text: original, suffix: ' World');
output(original, modified)
```

```
'Hello' 'Hello World'
```

### `cpy` does not deep-copy

`cpy` changes the *binding*, not the value. Structs have reference semantics
(SEMANTICS.md), so a `cpy` struct parameter still names the caller's struct
and a field assignment through it is visible to the caller:

```lift
type Point = struct(x: Int, y: Int);
function bump(cpy p: Point): Unit { p.y := 99 };

let var a = Point(x: 1, y: 2);
bump(p: a);
output(a)
```

```
Point { x: 1, y: 99 }
```

What `cpy` does let you do with a struct parameter is rebind it
(`p := Point(x: 0, y: 0)`) or assign its fields, which an ordinary parameter
does not allow.

## Mixed parameters

```lift
function process(base: Int, cpy accumulator: Int, multiplier: Int): Int {
    accumulator := accumulator + base;
    accumulator * multiplier
};
output(process(base: 2, accumulator: 3, multiplier: 10))
```

```
50
```

## Arguments

Every call names its arguments; they are evaluated in source order and then
bound by name, so the order at the call site is free. Unknown, duplicate and
missing names are compile errors. A call through an `Fn`-typed value is
also bound by name: function types retain their labels, for example
`Fn(value: Int): Int`. Those labels are part of the function type contract;
a function declared with `item: Int` cannot be assigned to that type without
an explicit wrapper lambda whose parameter is named `value`.

## What the backends do

- **Interpreter.** Every parameter gets a slot in the call's frame holding a
  `Value`. Values are cheap to clone: strings, lists and maps are reference
  counted and immutable, structs are shared `Rc`s. `cpy` only marks the slot
  as assignable.
- **JIT.** Arguments are passed *borrowed*: the callee never releases a
  parameter, and the caller releases an owned argument after the call. A
  `cpy` parameter of a heap type is retained on entry and released on exit,
  because the body may reassign it. See the ownership invariant at the top of
  `src/cranelift/codegen.rs`.

## Guidance

1. Leave parameters immutable unless the body actually reassigns them.
2. Use `cpy` for accumulator-style code where rebinding reads better than
   threading a new value through expressions.
3. Do not expect `cpy` to isolate a struct; build a new struct if you need a
   copy.

The corpus programs for these rules are listed in
[`../tests/README.md`](../tests/README.md).
