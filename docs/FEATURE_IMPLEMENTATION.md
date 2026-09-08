# Language feature implementation / continuation log

User authorization (2026-09-07): implement the language-review recommendations,
especially sets and constrained integers. Prefer compile-time checks; runtime
constraints and runtime type definitions are deferred. Membership must accept
an unconstrained value when the set has a constrained member type. Preserve
interpreter/JIT agreement. Continue autonomously within this scope.

## Intended sequence

1. Sets, integer intervals, membership, set algebra, and statically defined
   integer constraints. Add boundary checks at bindings, assignments, arguments,
   returns and collection/struct construction. Reject an unproved narrowing
   rather than silently insert a runtime check.
2. Immutable collection construction and traversal.
3. Enums with payloads and exhaustive match expressions.
4. General expression call targets and consistent labeled argument semantics.
5. User-defined generic types/functions.
6. Modules and exports; remainder and explicit numeric conversions.

## Design direction

- Closed integer intervals; empty intervals when lower > upper. Integer sets
  use normalized disjoint intervals, never expansion proportional to their
  cardinality. Difference supplies complement relative to an explicit universe.
- Set values and constrained integers are distinct: a domain is a collection;
  a constrained integer is one member. Reuse domain algebra for constraints.
- Constraints are checked statically. Widening to Int is always allowed;
  narrowing requires proof. `in` / `not in` accept the unrestricted base type.
- Mutable structs need an explicit stable-equality policy before being set
  members. Do not accidentally inherit the map key restriction as the permanent
  language definition.
- Keep all existing user changes, including untracked GEMINI.md.

## Current progress

- Completed stages 1 through 3 in both backends: compact integer sets, Set of T,
  range/set equality, membership and set algebra, static integer constraints,
  flow refinement for membership guards, immutable List/Map builders, and
  `for` traversal over List/Map/Range/Set.
- General expression call targets are also complete (`xs[0]()` / `factory()()`).
- Function types now retain parameter labels, and all direct and indirect
  calls bind by label after evaluating arguments in source order. Labels are
  unique and participate in function-type compatibility; aliases, collection
  elements, returned closures, and general expression call targets preserve
  them.
- Nominal payload enums, qualified constructors, and exactly exhaustive match
  expressions are complete in the parser, checker, interpreter and JIT.
- Updated the LSP, TextMate grammar, tree-sitter grammar and generated parser.
- Added [SETS_AND_CONSTRAINTS.md](SETS_AND_CONSTRAINTS.md), a cross-backend
  corpus program and integration tests for valid and rejected cases.
- Added a Scheme reader and evaluator written entirely in Lift as a broad
  interpreter/JIT differential and reference-counting stress test.
- Verification completed: full `cargo test`, clippy with warnings denied,
  98-program backend agreement corpus, tree-sitter generation/parse, and
  Valgrind on the enum and Scheme-interpreter corpus programs with zero
  definite or possible leaks. The
  Valgrind pass also led to explicit cleanup of Cranelift executable memory.
- User-defined generic types and functions are intentionally deferred while
  other work is considered. [GENERICS_DESIGN.md](GENERICS_DESIGN.md) records
  the recommended syntax, inference rules, and monomorphization path built on
  the now-uniform labeled function model.

## Commands

`cargo test`; `cargo fmt --all --check`; `cargo clippy --all-targets -- -D warnings`;
`scripts/validate_compiler.sh`; `cargo build --no-default-features`.

Do not describe the entire roadmap as complete when only a stage is complete.
