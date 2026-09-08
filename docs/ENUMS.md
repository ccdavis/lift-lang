# Enums and exhaustive matching

Lift enums are nominal sum types. Every variant has an explicit parameter
list, which may be empty, and payload fields use the same names and types as
function or struct parameters.

```lift
type Option = enum(Some(value: Int), None());
type Result = enum(Ok(value: Int), Error(message: Str));

let answer = Option.Some(value: 42);
let absent = Option.None()
```

Constructors are qualified by their type and their arguments are named. They
therefore retain Lift's source-order evaluation rule while allowing arguments
to be written in any order. Unknown, duplicate, missing, and ill-typed fields
are compile-time errors. Type aliases may also qualify a constructor; the
result still has the enum's original nominal identity.

`match` is an expression:

```lift
function unwrap_or(value: Option, fallback: Int): Int {
    match value {
        Some(item) => item,
        None() => fallback
    }
}
```

The matched expression is evaluated once. Each variant must appear exactly
once: missing, duplicate, and unknown arms are rejected at compile time. An
arm binds every payload field positionally in declaration order. Bindings are
immutable and local to that arm. All arms must produce compatible types.

There is deliberately no wildcard arm yet. Exact enumeration means adding a
variant makes every affected match fail to compile until its behavior is
decided. Runtime values reuse Lift's reference-counted struct storage, but
enum payloads cannot be accessed or assigned as struct fields; matching is the
only operation that opens a variant.

Enum values are not set members yet. Their immutability makes that a natural
extension, but the shared set runtime currently stores only Int, Str, and Bool;
compound structural members need an owned, backend-neutral representation.
