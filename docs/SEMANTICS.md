# Lift semantics: decisions

Where the interpreter and the JIT compiler disagreed, or where behaviour was
undefined, the following rules were decided on 2026-09-04. The guiding rule
was: choose the semantics that is simplest to implement identically in both
backends. Each item is pinned by tests that run in both modes.

| Topic | Rule |
|---|---|
| Integer arithmetic | Wraps on overflow (two's complement, like the JIT already did). No checked or saturating arithmetic. |
| Division | Integer division by zero is a runtime error in both backends. (There is no modulo operator.) |
| `and` / `or` | Short-circuit: the right operand is evaluated only when it can affect the result. |
| Argument evaluation | Call arguments are evaluated in source order, then bound to parameters by name. |
| Labeled arguments | Every call names its arguments. Unknown, duplicate and missing labels are compile errors for direct calls, methods, and calls through `Fn` values. Arguments evaluate in source order and then bind by label. Function types spell their interface as `Fn(label: Type): Return`; labels are part of type compatibility and must be unique. |
| Methods | A method body may not declare a `self` parameter; `self` is implicit. Built-in method arguments are checked by name and type like user methods. |
| Numeric types | `Int` and `Flt` mix only inside arithmetic and comparison operators, where the result is `Flt`. They never convert implicitly at a `let`, parameter, return, field or collection boundary. |
| Valueless expressions | `if` without `else`, `while`, `output`, assignment, and function/type definitions have type `Unit`. A `Unit` value cannot be bound with `let`, passed as an argument, returned from a function whose declared type is not `Unit`, or stored in a collection. |
| `if` without `else` | Its `then` branch must itself have type `Unit`; an `if` that produces a value needs an `else`. |
| Closures | A closure or nested function may capture only immutable (`let`) bindings and parameters. Capturing a `let var` binding is a compile error; copy it into an immutable `let` first. Captures are therefore by value and by reference at once. |
| Structs | Struct values have reference semantics: `let b = a` makes `b` and `a` the same struct, and a field assignment through either is visible through both. Mutability (`let var`) governs the binding, not the value. |
| `cpy` parameters | `cpy` makes the parameter binding mutable inside the function. It does not deep-copy: a `cpy` struct parameter still shares the caller's struct. |
| Struct types | Nominal: two struct types with identical fields are different types. |
| Enums and matching | Enums are nominal sum types whose variants may carry named fields. Construction uses `Type.Variant(field: value)`. `match` must name every variant exactly once; each arm binds all payload fields positionally and produces a compatible type. |
| Equality | `=` and `<>` are structural for numbers, strings, lists, maps and structs; function values compare by identity. Sets and ranges compare membership; empty intervals compare equal. Integer sets and ranges can be compared directly. |
| Ordering | `<`, `<=`, `>`, `>=` are defined for `Int` and `Flt` only. |
| Strings | Stored without their quotes. Literals accept the escapes `\'`, `\\`, `\n`, `\t`. `len` and the indices of `substring` count characters, not bytes (strings cannot be indexed with `[]`). `output` prints strings in single quotes. |
| `substring` / `slice` | Require `0 <= start <= end <= len`; anything else is a runtime error. |
| Indexing | An out-of-bounds list index or a missing map key is a runtime error. |
| Maps | Keys are `Int`, `Str` or `Bool`. Display and `keys()`/`values()` order is by key value. |
| Shadowing | A `let` in a nested block shadows the outer binding for the rest of that block. A second `let` of the same name in the same scope is an error. |
| Type aliases | `type Name = T` is a distinct nominal name for `T` for method lookup, but structurally identical to `T` everywhere else. Methods defined on the alias are found on values typed with the alias, including results of methods that return the alias. Aliases may chain to any depth; a cycle is a compile error. |
| Recursion | The interpreter enforces a call-depth limit and reports a runtime error past it. Both backends run programs on a 64 MB stack. |
| Sets and constraints | `Set of T`, `set xs`, set algebra, membership, integer constraints (`type T = Int in (1..9)`), and `for` work in both backends. Narrowing requires a static proof. See [SETS_AND_CONSTRAINTS.md](SETS_AND_CONSTRAINTS.md). |
| Removed syntax | Old range-constrained syntax (`type T = 0 to 100`), old enum syntax (`type T = (A, B)`), and `return` remain unsupported. `Range` is a nameable type: `let r: Range = 1..10`. |
| Reserved words | `output` and `len` are reserved. Identifiers are `[a-zA-Z_][a-zA-Z0-9_]*`. |
| Errors | The CLI exits 0 on success, 1 on a runtime error, 2 on a type error, 3 on a parse error. Every error carries a source position. |
