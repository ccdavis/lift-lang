# Sets, integer constraints, and collection construction

These features run in both the interpreter and the Cranelift JIT. They share
the same integer-domain algebra and semantic checks.

## Sets and intervals

```lift
let choices: Set of Int = set [1, 3, 3];
let window = 5..50;
let allowed = choices union window difference 10..20;
output(8 in allowed, 15 not in allowed);
output(allowed intersection 1..9, 5..9 subset allowed);
output(1..3 = set [3, 2, 1]);
let empty: Set of Str = set [];
```

`Set of T` currently supports `Int`, `Str`, `Bool`, and integer constraints
or aliases of these types. `set xs` converts a list, range or existing set;
it removes duplicates. Empty set literals need an annotation on their binding.
There are no implicit List/Range-to-Set conversions at assignment boundaries:
use `set (5..50)` when a Set value is required.

`union`, `intersection`, `difference` and `subset` accept sets, integer ranges,
and lists of supported members. Algebra returns a Set; `subset` returns Bool.
Operands must have the same unrestricted base member type. List equality still
compares order and duplicates; set equality compares membership. Integer ranges
and integer sets can be compared directly for equality.

`a..b` includes both endpoints and is empty when `a > b`. Integer sets store
normalized disjoint intervals, so even the entire signed 64-bit domain does
not require allocating one entry per integer. All empty intervals compare
equal. `Range` remains a distinct, compatible source for set operations;
its existing printed `a..b` spelling is retained.

Use `universe difference exclusions` for complement. No implicit universe is
chosen. `in` and `not in` also work on lists and map keys. Membership accepts
the unrestricted base member type, even when the collection has constrained
members. For map values, write `x in map.values()` explicitly.

Precedence, low to high: equality; membership/subset/numeric comparison;
union/difference; intersection; range; addition/subtraction; multiplication/
division; unary operators; postfix calls/access. `not` binds below equality,
as before. `set` is a unary operator: write `set (5..50)` to convert a range.

`len` accepts sets and ranges. A cardinality greater than the largest Int
reports an error rather than overflowing. Iteration does not compute a
cardinality and therefore has no such endpoint restriction.

## Statically defined integer constraints

```lift
type Working = Int in (5..50 difference 10..20);
type Small = Int in (5..9);

let small: Small = 7;
let wide: Working = small;
let ordinary: Int = wide;
let selected: Set of Working = set [5, 8, 21];

function accept(n: Working): Working { n };
function choose(n: Int): Working {
    if n in Working { accept(n: n) } else { 5 }
};
output(choose(n: 8), choose(n: 15), 0 not in selected)
```

`Working` in a type position is one integer constrained by the domain. In a
value position it denotes the domain set. `Set of Working` is a collection
whose every member must satisfy the domain. A variable binding takes precedence
over a same-named domain in value expressions.

Domain expressions support constant integer arithmetic, intervals, explicit
integer members (`set [5, 8, 21]`), set algebra, and references to other integer
domains. Type definitions are registered and validated before the rest of
their block, so same-block `let` bindings are not available to type definitions.
Domain references may point forward to another type; cycles are errors.
Arbitrary user function execution and runtime-dependent type definitions are
not supported.

The checker verifies bindings, assignments, parameters, returns, struct fields,
collection literals, and collection-building methods. Widening to Int is safe;
moving between constraints requires a subset proof. It recognizes constants,
immutable integer bindings, constrained values, and conservative bounds for
addition, subtraction and multiplication. Arithmetic whose possible overflow
cannot be proved safe loses the narrowing proof. Constant arithmetic follows
Lift's existing wrapping semantics.

For an immutable integer `x`, `if x in Domain` refines `x` in the matching arm;
`not in` reverses the arms. The other arm uses the explicit Int universe minus
the known domain. Membership in a dynamically supplied `Set of Working` proves
Working membership in the successful arm, but absence from that particular
set does not prove absence from Working. Proofs are scoped to the arm.
Mutable bindings and arbitrary Boolean combinations are not flow-refined yet.

Unproved narrowing is a compile-time error. No implicit runtime constraint
check is inserted, and no unchecked narrowing cast is provided. Explicit
membership guards can of course execute at runtime.

Integer constraints are erased to the ordinary Int representation only after
checking. Function types use contravariant parameters and covariant results:
a function accepting only Working must not be passed where a function accepting
any Int is required.

## Traversal and immutable builders

```lift
type Digit = Int in (0..9);
let var digits: List of Digit = [];
for digit in 1..3 { digits := digits.append(item: digit) };
output(digits.updated(index: 0, item: 9));
output(digits.concat(other: [4, 5]));

let var table: Map of Str to Digit = #{};
table := table.with(key: 'answer', value: 4);
for key in table { output(key, table[key]) };
output(table.without(key: 'answer'))
```

`for name in expression { body }` returns Unit. It evaluates the source once
and traverses its snapshot. The binding is immutable, local to the iteration,
and closures capture each iteration's value independently. Lists preserve
sequence order; maps iterate keys in key order; sets iterate integers/strings
in ascending order and booleans as false then true. Empty sources do nothing.
Ranges traverse ascending values and stop safely at the largest Int.

All builders return new collections and preserve their inputs:

| Receiver | Method | Meaning |
|---|---|---|
| List of T | `append(item: T)` | Add one element |
| List of T | `concat(other: List of T)` | Concatenate sequences |
| List of T | `updated(index: Int, item: T)` | Replace an existing element; bounds checked |
| Map of K to V | `with(key: K, value: V)` | Insert or replace an entry |
| Map of K to V | `without(key: K)` | Remove an entry; missing keys leave equal contents |

The builders preserve member constraints. Copies are shallow: existing struct
members retain Lift's shared reference semantics. Builders currently copy the
container; repeated append can therefore be quadratic.

Function-valued expressions can now be called directly: `callbacks[0]()` and
`make_function()(x: 3)`. The callee is evaluated once before its arguments.
Every call binds by label, including calls through Fn-typed values.

## Remaining design work

User-defined generics, modules/exports, and comprehensions remain on the
roadmap.
Set membership for floats, compound values and enum values is not implemented.
Mutable struct equality needs a deliberate policy before allowing such members.
See [FEATURE_IMPLEMENTATION.md](FEATURE_IMPLEMENTATION.md) for continuation work.
