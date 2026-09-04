# Methods on collection type aliases

User-defined methods work on aliases of `List` and `Map` exactly as on
aliases of primitive types: the alias is a method namespace, and values
typed with it keep every built-in method of the underlying collection.

## Custom methods on a list alias

```lift
type Errors = List of Str;

function Errors.has_errors(): Bool {
    not self.is_empty()
};

function Errors.count(): Int {
    len(self)
};

let errors: Errors = ['Error 1', 'Error 2'];
output(errors.has_errors(), errors.count(), len(errors))
```

```
true 2 2
```

## Custom methods on a map alias

```lift
type AgeMap = Map of Str to Int;

function AgeMap.has_person(name: Str): Bool {
    self.contains_key(key: name)
};

let ages: AgeMap = #{'Alice': 25, 'Bob': 30};
output(ages.has_person(name: 'Alice'), ages.has_person(name: 'Zed'), ages.keys())
```

```
true false ['Alice','Bob']
```

## Built-in methods and `len` on aliases

```lift
type Names = List of Str;

let names: Names = ['Alice', 'Bob', 'Carol'];
output(names.first(), names.reverse(), names.join(separator: '/'), len(names))
```

```
'Alice' ['Carol','Bob','Alice'] 'Alice/Bob/Carol' 3
```

## Element aliases survive `first()` and `last()`

A built-in that returns an *element* of the receiver returns it with the
element type as written in the alias, so methods on that element alias are
callable on the result:

```lift
type Name = Str;
type Names = List of Name;

function Name.greet(): Str { 'hi ' + self };

let ns: Names = ['ann', 'bob'];
output(ns.first().greet(), ns.last().greet())
```

```
'hi ann' 'hi bob'
```

## Limitation: the receiver alias is lost by methods that return a new collection

`slice`, `reverse`, `split`, `keys` and `values` are typed to return the
underlying collection type (`List of Str`), not the receiver's alias
(`Names`). A method declared on the alias is therefore not found on their
result:

```lift
type Names = List of Str;

function Names.format_list(): Str {
    self.join(separator: ', ')
};

let names: Names = ['Alice', 'Bob', 'Carol'];
output(names.slice(start: 0, end: 2).format_list())
```

```
Name Error: line 8, col 8: no method 'format_list' on type List of Str; a method 'format_list' exists on type Names
```

The workaround is to bind the intermediate result with the alias type:

```lift
type Names = List of Str;

function Names.format_list(): Str {
    self.join(separator: ', ')
};

let names: Names = ['Alice', 'Bob', 'Carol'];
let subset: Names = names.slice(start: 0, end: 2);
output(subset.format_list())
```

```
'Alice, Bob'
```

Lifting this would need a `Self` return type for built-in methods (so that
`slice` on `Names` returns `Names`). The checker instantiates built-in
signatures from the receiver's *element*, *key* and *value* types only (see
`resolve_head` in `src/semantic/mod.rs`), which is why element aliases
survive and receiver aliases do not.

The corpus programs for collection aliases are listed in
[`../tests/README.md`](../tests/README.md).
