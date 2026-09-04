# Mutability in Lift

Lift bindings are immutable unless declared otherwise:

- **`let`** — an immutable binding (the default, and the one to reach for).
- **`let var`** — a mutable binding that may be reassigned with `:=`.

Mutability is a property of the *binding*, not of the value. Strings, lists,
maps and ranges are immutable values in any case; a struct is a shared value
that can be changed through a `let var` binding (see [SEMANTICS.md](SEMANTICS.md)).

## Syntax

```lift
let x = 5;              // immutable, type inferred
let y: Int = 10;        // immutable, explicit type
let var count = 0;      // mutable, type inferred
let var message: Str = 'Hello';  // mutable, explicit type

count := count + 1;     // assignment
message := 'World';
output(x, y, count, message)
```

```
5 10 1 'World'
```

## The assignment expression `:=`

- Reassigns a `let var` binding, a `cpy` parameter, or a field of a struct
  held in a `let var` binding (`p.x := 1`).
- Is an expression of type `Unit`: it cannot be bound, passed or returned.
- Is type-checked: the new value must have the binding's type.
- Assigning to a `let` binding or an ordinary parameter is a compile error.

```lift
let var x = 5;
x := 10;
x := x + 5;
output(x)
```

```
15
```

## Scope rules

A `let var` declared in an outer scope can be assigned from an inner block;
the change persists. A closure or nested function, however, may not capture
a `let var` at all: copy the value into a `let` first.

```lift
let var outer = 1;
{
    output(outer);
    outer := 2;
    output(outer)
};
output(outer)
```

```
1
2
2
```

## With collections and structs

Reassigning a mutable binding replaces the whole value. Collections have no
in-place mutation methods, so this is the only way a list-typed variable
changes:

```lift
let var numbers = [1, 2, 3];
output(len(numbers));
numbers := [4, 5, 6, 7];
output(len(numbers));

type Point = struct(x: Int, y: Int);
let var p = Point(x: 1, y: 2);
p.x := 10;
output(p)
```

```
3
4
Point { x: 10, y: 2 }
```

## Error messages

Assigning to an immutable binding:

```lift
let x = 5;
x := 10
```

```
Type check Error: line 2, col 1: Cannot assign to immutable variable 'x'. Use 'let var' to declare mutable variables.
```

Assigning a value of the wrong type:

```lift
let var x: Int = 5;
x := 'hello'
```

```
Type check Error: line 2, col 6: cannot assign to 'x': expected Int, got Str
```

Assigning to a field through an immutable binding:

```lift
type Point = struct(x: Int, y: Int);
let p = Point(x: 1, y: 2);
p.x := 3
```

```
Type check Error: line 3, col 1: Cannot assign to field of immutable struct. Use 'let var' to declare mutable structs.
```

Capturing a mutable binding in a closure:

```lift
let var n = 0;
function f(): Int { n + 1 };
output(f())
```

```
Type check Error: line 2, col 21: cannot capture mutable variable 'n' in a closure; copy it into an immutable `let` first
```

All of these exit with status 2.

## Guidance

1. Default to `let`; use `let var` only for values that are reassigned.
2. Prefer building a new value over reassigning where the code stays clear.
3. Name mutable bindings for what accumulates in them (`count`, `total`).

The corpus programs that exercise these rules are listed in
[`../tests/README.md`](../tests/README.md).
