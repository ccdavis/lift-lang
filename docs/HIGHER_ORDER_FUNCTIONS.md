# Higher-order functions

Functions are values in Lift. A value of type `Fn(a: T1, b: T2): R` can be bound
with `let`, passed as an argument, returned from a function, stored in a
collection, and called. Both backends support all of this, including
closures that capture variables from the scope where they were created.

## Function types and lambdas

```
Fn(value: Int): Int           // one parameter
Fn(left: Int, right: Int): Bool     // two parameters
Fn(): Unit             // no parameters, no value
```

A lambda is written with the `Lambda` keyword and the same signature syntax
as a named function:

```lift
let square = Lambda(n: Int): Int { n * n };
let greet: Fn(value: Str): Str = Lambda(value: Str): Str { 'hi ' + value };
output(square(n: 5), greet(value: 'Lift'))
```

```
25 'hi Lift'
```

A named function is a value too, and can be used wherever an `Fn` is
expected:

```lift
function inc(value: Int): Int { value + 1 };
let f = inc;
let g: Fn(value: Int): Int = inc;
output(f(value: 1), g(value: 2))
```

```
2 3
```

`output(f)` prints the labeled function type, such as `<fn(x: Int): Int>`.

## Calling through a function value

Function types carry parameter labels, so calls through variables and
parameters bind by label exactly like direct calls. Labels are part of the
function type contract: `Fn(value: Int): Int` is not interchangeable with
`Fn(index: Int): Int`, even though the value types match. A named function or
lambda used where an `Fn` type is expected must therefore declare the same
labels. Source order at a call site is free:

```lift
function apply(f: Fn(value: Int): Int, v: Int): Int { f(value: v) };
function apply_twice(f: Fn(value: Int): Int, v: Int): Int {
    f(value: f(value: v))
};

output(apply(f: Lambda(value: Int): Int { value * 2 }, v: 5));
output(apply_twice(f: Lambda(value: Int): Int { value + 10 }, v: 3))
```

```
10
23
```

Unknown, duplicate, and missing labels are compile errors. Function-valued
expressions can be called directly as well, including
`handlers[0](value: 1)` and `factory()(value: 1)`.

## Captures and closures

A lambda or nested function may use the immutable `let` bindings and the
parameters of the scopes around it. Because those bindings can never change,
capturing them by value and by reference is the same thing, which is what
lets both backends implement captures the same way.

```lift
let k = 10;
let add_k = Lambda(x: Int): Int { x + k };

function make_adder(n: Int): Fn(value: Int): Int {
    Lambda(value: Int): Int { value + n }
};
let add5 = make_adder(n: 5);

function outer(a: Int): Int {
    function inner(b: Int): Int { a + b };
    inner(b: 1)
};

output(add_k(x: 1), add5(value: 1), outer(a: 41))
```

```
11 6 42
```

Capturing a `let var` binding is a compile error — copy it into a `let`
first:

```lift
let var n = 0;
function f(): Int { n + 1 };
output(f())
```

```
Type check Error: line 2, col 21: cannot capture mutable variable 'n' in a closure; copy it into an immutable `let` first
```

## Writing higher-order functions

User-defined combinators can use `for` traversal and the immutable
`append`, `concat`, and `updated` builders. The manual `while` and index
style below remains valid and is useful for folds that need an index.

```lift
function sum_with(xs: List of Int, f: Fn(value: Int): Int): Int {
    let var i = 0;
    let var total = 0;
    while i < (len(xs)) {
        total := total + f(value: xs[i]);
        i := i + 1
    };
    total
};

function count_if(xs: List of Int, pred: Fn(value: Int): Bool): Int {
    let var i = 0;
    let var n = 0;
    while i < (len(xs)) {
        if pred(value: xs[i]) { n := n + 1 };
        i := i + 1
    };
    n
};

function for_each(xs: List of Str, f: Fn(value: Str): Unit): Unit {
    let var i = 0;
    while i < (len(xs)) { f(value: xs[i]); i := i + 1 }
};

let nums = [1, 2, 3, 4, 5];
output(sum_with(xs: nums, f: Lambda(value: Int): Int { value * value }));
output(count_if(xs: nums, pred: Lambda(value: Int): Bool { value / 2 * 2 = value }));
for_each(xs: ['a', 'b'], f: Lambda(value: Str): Unit { output(value.upper()) })
```

```
55
2
'A'
'B'
```

Note `(len(xs))`: `len` is a statement-level form and must be parenthesised
to appear as an operand.

## How the backends implement it

- **Interpreter.** A function value is a `Closure`: the function plus the
  frame it was created in. A call creates a frame chained to that captured
  frame rather than to the caller's, so free variables are found by the same
  slot lookup as any local.
- **JIT.** Every function, named or anonymous, is compiled once. Variables
  it reads from enclosing scopes become hidden trailing parameters on
  direct calls, which keeps calls to named functions flat. When a function
  is used as a value, a heap `LiftClosure` record is allocated holding a
  reference count, a pointer to a per-function *thunk*, and the captured
  values (with type tags, so heap captures are retained and released with
  the closure). An indirect call loads the thunk pointer and calls it with
  the closure and the arguments; the thunk unpacks the captures and calls
  the body. Closures are reference counted like every other heap value under
  the ownership rule in `src/cranelift/codegen.rs`.

Type aliases can name function types (`type IntOp = Fn(left: Int, right: Int): Int`), and
equality on function values holds only for the same closure.
