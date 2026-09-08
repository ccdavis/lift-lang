# Lift test corpus

`tests/*.lt` are Lift programs that run in **both** backends. Every program
is run by `tests/corpus_tests.rs` (`cargo test --test corpus_tests`) and by
`scripts/validate_compiler.sh`, which apply the same rules:

* **Ordinary program** — the interpreter and `--compile` both exit 0, print
  identical stdout, and that stdout equals `tests/expected/NAME.out`.
* **Error program** — the file name contains `error`. Both modes exit with
  the same non-zero status: 1 for a runtime error, 2 for a type error, 3 for
  a parse error. For status 2 and 3 (produced by the shared front end)
  stderr must be identical as well; for status 1 only stdout is compared,
  because the interpreter reports a source position and the JIT does not.
  An error program exercises exactly one error, so each error has its own
  file.

The Rust unit/integration suites (`integration_tests.rs`,
`interpreter_tests.rs`, `typecheck_tests.rs`, `strings_tests.rs`,
`lsp_tests.rs`) live alongside; a few of the integration tests also load
corpus programs through `run_lift_file`.

## Running

```bash
cargo test --test corpus_tests        # whole corpus, both modes, against tests/expected
scripts/validate_compiler.sh          # same checks from the shell, with diffs
scripts/validate_compiler.sh tests/test_lists.lt   # one program
cargo run -- tests/test_lists.lt      # interpreter
cargo run -- --compile tests/test_lists.lt         # JIT
```

## Expected outputs

`tests/expected/NAME.out` holds the interpreter's stdout for every ordinary
program. After adding or changing a program, check its output by hand, then
(re)generate the file with

```bash
UPDATE_EXPECTED=1 scripts/validate_compiler.sh tests/NAME.lt
```

`UPDATE_EXPECTED` only writes for programs that already pass in both modes;
a program that is right in the interpreter but wrong in the JIT gets its
file written by hand from `cargo run -- tests/NAME.lt`. Error programs have
no expected file.

## Writing a new program

1. Name it for the behaviour it pins (`test_map_ordering.lt`), and put
   `error` in the name if and only if it is meant to fail.
2. Start with a comment saying what is being exercised, and annotate the
   `output` lines with the values they should print.
3. Keep it focused: one topic per file, one error per error file.
4. Remember that calls are keyword-only (`f(x: 1)`), that `len(x)` cannot
   be an operand of a binary operator (bind it with `let` first), and that
   `to`, `of`, `output` and `len` are reserved words.
5. Generate the expected file and run both the corpus test and the script.

## Programs

### Values, operators and literals

| File | Exercises |
|---|---|
| `test_float.lt` | Flt arithmetic and its printed form |
| `test_negative_numbers.lt` | Negative literals and unary minus in arithmetic, comparison and calls |
| `test_wrapping_overflow.lt` | Int arithmetic wraps on overflow (two's complement) |
| `test_logical_operators.lt` | `and`/`or` truth tables, with comparisons, variables and in `if` |
| `test_short_circuit.lt` | `and`/`or` evaluate the right operand only when needed; the guard idiom on an empty list |
| `test_not_operator.lt` | `not`, double negation, `not` over comparisons, logic and calls |
| `test_structural_equality.lt` | `=`/`<>` are structural for numbers, strings, ranges, lists, maps and structs |
| `test_string_escapes.lt` | The `\'` `\\` `\n` `\t` escapes and their lengths |
| `test_unicode_strings.lt` | `len`, `substring` and the other Str methods count characters on non-ASCII text |
| `test_comments.lt` | Line and block comments in every position |
| `test_identifiers.lt` | Underscores in variable, parameter, function, type and field names; `_` alone |
| `test_output_spacing.lt` | Whitespace before `(`/`[` and around `.` is insignificant (`output (x)`) |
| `test_pattern.lt` | Multi-argument `output` printing a small pattern |

### Variables and assignment

| File | Exercises |
|---|---|
| `test_mutability.lt` | `let` vs `let var`, reassignment of Int, Str and List, annotated `let var` |
| `test_assignment.lt` | `:=` with every value type, in blocks, to outer-scope variables, with `len()` |
| `test_type_resolution.lt` | Types of `let` bindings inferred from literals, expressions and annotated empty collections |
| `test_typechecker.lt` | Annotated and inferred lets, a function, and an `if` as the program value |
| `type_checking_examples.lt` | Flt/Str/Bool lets, concatenation, an `if` bound with `let` |

### Control flow

| File | Exercises |
|---|---|
| `test_else_if.lt` | An `else if` chain bound with `let` |
| `test_if_no_else.lt` | `if` without `else` as a statement, both branches taken |
| `test_if_type_inference.lt` | Type inference of `if` values of every type, nested ifs, ifs in function bodies, ifs yielding lists and maps |
| `test_recursion_depth.lt` | Recursion 30 deep |
| `test_recursion_locals.lt` | Recursion where each frame has Int and Str locals that must survive the recursive call |

### Functions, closures and higher-order functions

| File | Exercises |
|---|---|
| `test_cpy_params.lt` | Immutable parameters, `cpy` parameters of Int and Str, list parameters, a `cpy` accumulator through recursion |
| `test_nested_calls.lt` | Calls nested in arguments, receivers, operands, indices and `if` conditions |
| `test_arg_eval_order.lt` | Arguments are evaluated in source order and bound by name; operand, element, field and receiver order |
| `test_closure_capture.lt` | Named inner functions capturing outer `let` bindings, directly and transitively |
| `test_closure_factory.lt` | A function returning a lambda that captures its parameters; labeled calls through `Fn` values |
| `test_function_as_value.lt` | A named function bound with `let`, passed to a HOF, chosen by an `if`, annotated with `Fn` |
| `test_fn_var_inference.lt` | Type inference for calls through `Fn`-typed lets and parameters |
| `test_hof_apply.lt` | Lambdas passed to `apply`/`apply_twice` |
| `test_hof_capture.lt` | Lambdas passed to a HOF that capture Int and Str bindings; a lambda stored in a `let` |
| `test_hof_full.lt` | User-written `reduce_int` and `count_if` over a list with lambda arguments |
| `test_named_returns_lambda.lt` | A named function whose body creates a lambda and passes it to a HOF |

### Methods and type aliases

| File | Exercises |
|---|---|
| `test_implicit_self.lt` | Methods on `Str` with implicit `self`, extra parameters, and chaining |
| `test_ufcs.lt` | The same method called as `obj.m()` and as `m(self: obj)` |
| `test_builtins.lt` | Built-in Str and List methods in both syntaxes, mixed with a user method |
| `test_string_methods.lt` | Every built-in Str method |
| `test_list_methods.lt` | Every built-in List method, including `join` and an annotated empty list |
| `test_map_methods.lt` | Every built-in Map method with Str and Int keys |
| `test_len.lt` | `len()` on Str, List and Map literals, variables and in arithmetic |
| `test_define_type.lt` | Type aliases of primitives, lists and maps used in lets and function signatures; alias of an alias |
| `test_user_methods.lt` | User methods on Flt and Int aliases: several aliases per base type, else-if chains, parameters, chaining, inferred alias results |
| `test_user_methods_strings.lt` | User methods on Str aliases mixed with built-in Str methods; typed `let` to get back to the alias |
| `test_collection_type_methods.lt` | User methods on `List of Str` and `Map of Str to Int` aliases; built-ins and `len` on alias values |

### Collections

| File | Exercises |
|---|---|
| `test_lists.lt` | List literals of every element type, expressions and variables as elements, nested and empty lists |
| `test_list_indexing.lt` | List indices as literals, variables and expressions; nested and literal-list indexing |
| `test_maps.lt` | Map literals with Int, Str and Bool keys; expression values; lists and maps as values; empty map |
| `test_map_indexing.lt` | Map keys as literals, variables and expressions; lists in maps and maps in lists |
| `test_map_ordering.lt` | Maps print and `keys()`/`values()` list entries in key order for Str, Int and Bool keys |
| `test_ranges.lt` | Range literals from literals, variables and expressions; `Range`-typed, mutable and aliased variables; ranges in a list |
| `test_range_function.lt` | A Range passed to and returned from functions |

### Structs

| File | Exercises |
|---|---|
| `test_struct_definition.lt` | Struct types with Int, Str, Flt and Bool fields; construction and printing |
| `test_struct_field_access.lt` | Field reads, nested field reads, fields as arguments |
| `test_field_mutation.lt` | Field assignment through a `let var` binding |
| `test_struct_aliasing.lt` | Reference semantics: two bindings and a `cpy` parameter share one struct |
| `test_struct_comparison.lt` | `=`/`<>` on flat and nested structs, before and after mutation |
| `test_struct_methods.lt` | Methods on a struct type reading `self` fields |

### Memory management (JIT reference counting)

Small programs kept as isolated repros for `scripts/valgrind_check.sh`.

| File | Exercises |
|---|---|
| `test_refcount_basic.lt` | Str, List, Map and Range values released at scope exit |
| `test_refcount_simple.lt` | Values held only in variables, program result Int |
| `test_refcount_sharing.lt` | `let y = x` sharing a Str |
| `test_refcount_reassign.lt` | Repeated `:=` of a Str |
| `test_refcount_assign_replaces.lt` | `:=` of a List inside a function releases the old list |
| `test_refcount_first_after_let.lt` | `first()` on a list local |
| `test_refcount_nested_share.lt` | A list stored twice in an outer list |
| `test_refcount_complex_scoping.lt` | Reassignment plus a nested block that shares the list |
| `test_refcount_functions.lt` | A Str returned through a parameter; a loop counter |
| `test_refcount_let_shadow.lt` | `let` of lists and maps inside `while` bodies |
| `test_refcount_loop.lt` | 1000 Str reassignments in a loop |
| `test_refcount_struct_field.lt` | A struct holding a list, released at function exit |
| `test_recursive_release.lt` | Strings inside lists and maps, and a string read out by index |
| `test_temp_cleanup.lt` | Temporaries from concatenation, method results and literals |
| `test_temp_stress.lt` | Many temporaries: map keys, concat chains, method results, a loop |
| `test_call_arg_refcount.lt` | Heap temporaries passed as arguments to functions, methods and lambdas, including a reordered labeled indirect call |
| `test_self_rebind.lt` | `x := x` for Str, List and Map |

### Larger programs

| File | Exercises |
|---|---|
| `test_scheme_interpreter.lt` | A Scheme reader and evaluator written in Lift: recursive syntax/value types, environments, lexical procedures, list primitives and Scheme-level recursion |
| `mandelbrot_tiny_computed.lt` | Mandelbrot membership by recursion with Flt locals and a captured `max_iter` |
| `mandelbrot_visual.lt` | A static ASCII Mandelbrot printed line by line |

### Error programs

| File | Exit | Error |
|---|---|---|
| `test_div_by_zero_error.lt` | 1 | Integer division by zero |
| `test_list_index_out_of_bounds_error.lt` | 1 | List index past the end |
| `test_map_missing_key_error.lt` | 1 | Map key not present |
| `test_empty_list_first_error.lt` | 1 | `first()` on an empty list |
| `test_substring_range_error.lt` | 1 | `substring` with start > end |
| `test_type_error.lt` | 2 | `Int + Str` |
| `test_int_flt_boundary_error.lt` | 2 | Int passed to a Flt parameter |
| `test_keyword_arg_error.lt` | 2 | Argument name that is not a parameter |
| `test_immutable_error.lt` | 2 | `:=` to a `let` binding |
| `test_immutable_params_error.lt` | 2 | `:=` to a non-`cpy` parameter |
| `test_mutable_capture_error.lt` | 2 | A lambda capturing a `let var` |
| `test_if_without_else_value_error.lt` | 2 | An `if` without `else` whose branch has a value |
| `test_let_unit_error.lt` | 2 | Binding a Unit-valued `if` with `let` |
| `test_if_type_mismatch_error.lt` | 2 | `if` branches of different types |
| `test_empty_list_needs_annotation_error.lt` | 2 | `let x = []` without a type |
| `test_needs_annotation_error.lt` | 3 | Lambda parameter without a type (`Lambda(x)`) |
| `test_int_literal_overflow_error.lt` | 3 | Integer literal outside 64 bits |
| `test_unknown_escape_error.lt` | 3 | `\q` in a string literal |
