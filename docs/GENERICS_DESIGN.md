# Deferred generics design

Generics are deliberately deferred. This note records the recommended path so
other language work can proceed without losing the design constraints already
established by sets, constrained integers, enums, and labeled function types.

## Recommended surface syntax

Use square brackets for compile-time type parameters and type application:

```lift
function identity[T](value: T): T { value };

type Pair[Left, Right] = struct(left: Left, right: Right);
type Maybe[T] = enum(Some(value: T), None());
```

Infer function type arguments from labeled value arguments whenever the result
is unambiguous:

```lift
let n = identity(value: 42);          // identity[Int]
let p = Pair[Int, Str](left: 1, right: 'one');
```

Allow an explicit function specialization as an escape hatch:

```lift
let empty = identity[List of Int](value: []);
```

Square-bracket arguments are ordered type application, not runtime function
arguments. Parenthesized runtime arguments remain labeled, and `Fn` labels
remain part of type compatibility. Thus a specialized function type is still
written `Fn(value: Int): Int`, not an unlabeled callable type.

## Recommended semantics

- Type parameters denote types only; they are not runtime values.
- Infer them by structurally unifying concrete argument and expected-result
  types with the declared parameter and result types. Unification must recurse
  through `List`, `Set`, `Map`, `Fn`, and instantiated nominal types.
- Report conflicting or underconstrained type parameters at compile time. Do
  not choose a default type and do not insert runtime dispatch.
- A generic function used as a value may specialize from an expected `Fn`
  type. Without enough context it requires explicit type arguments.
- Generic structs and enums stay nominal. `Pair[Int, Str]` and
  `Pair[Str, Int]` are different concrete types, but both belong to the one
  generic declaration for diagnostics and method lookup.
- Preserve constrained integer types during inference. Canonicalize their
  normalized domains when forming a specialization key.
- Defer bounds, interfaces/traits, variance declarations, and generic methods
  until unconstrained generic declarations are stable. Initially, each
  concrete specialization is checked using the ordinary Lift rules; an
  operation unsupported by that specialization is a compile-time error.

## Compiler strategy: monomorphization

Do not erase generic types in the backends. Lift values have genuinely
different native representations: `Flt` uses a floating-point value, integer
types use an integer value, and strings/collections/structs/functions use
reference-counted pointers. Erasure would require a new boxed dynamic-value
ABI and would make the interpreter and JIT easier to diverge.

Instead, add a front-end specialization phase:

1. Register generic functions and types as templates in their lexical scopes.
2. At each use, infer or read the concrete type arguments and form a canonical
   specialization key from the declaration identity plus resolved types.
3. Cache the key before checking the body, so ordinary recursive generics
   terminate; diagnose an unbounded chain of polymorphic recursive
   specializations.
4. Clone the declaration, substitute every type parameter recursively, give
   the clone an internal collision-free identity, and retain the source name
   and span for diagnostics.
5. Feed the concrete clone through the existing name resolver, type checker,
   closure analysis, interpreter, and Cranelift compiler. Neither backend
   should contain generic-only execution logic.
6. Materialize each specialization in the defining lexical scope so captures,
   nested functions, aliases, and forward references retain their current
   meaning.

Keeping specialization before backend lowering is the central design choice:
both backends continue consuming the same fully resolved, monomorphic AST.

## Suggested implementation order

1. Add parsed type-parameter lists and applied type references, with duplicate,
   unknown, and arity diagnostics. Update both editor grammars.
2. Implement substitution and canonical specialization keys independently of
   either backend.
3. Add explicitly specialized generic functions, then inference from labeled
   arguments and expected `Fn` types.
4. Add generic aliases and structs, followed by generic enums and exhaustive
   matching.
5. Add recursion, closures, function values, and nested-scope specialization.
6. Only then consider generic methods and a bounds/interface design.

Every step should add interpreter/JIT agreement cases for `Int`, `Flt`, and at
least one reference-counted type. Include negative tests for inference
conflicts, missing type information, arity, label mismatch, invalid concrete
operations, and runaway polymorphic recursion. Run Valgrind on a specialization
that accepts and returns heap values.
