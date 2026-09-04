# User-defined methods

Methods can be defined on type aliases, on struct types, and on the built-in
types `Int`, `Flt`, `Bool`, `Str`, `List`, `Map` and `Range`:

```
function TypeName.method_name(params): ReturnType { body }
```

Inside the body `self` is the receiver. It is implicit: declaring a `self`
parameter is an error (`self is implicit in a method and cannot be declared
as a parameter`). A method is called with dot syntax, `value.method(args)`,
or as a plain function with the receiver as the `self` argument,
`method(self: value, args)` — the two forms are interchangeable.

## Methods on aliases

An alias is structurally the same as the type it names, but it is its own
name for method lookup:

```lift
type Temperature = Flt;

function Temperature.to_celsius(): Temperature {
    (self - 32.0) / 1.8
};

let temp: Temperature = 98.6;
output(temp.to_celsius())
```

```
36.99999999999999
```

A value typed with an alias still has all the built-in methods of the
underlying type, and user and built-in methods chain freely:

```lift
type Message = Str;

function Message.exclaim(): Message {
    self + '!'
};

let msg: Message = 'hello';
output(msg.upper(), msg.exclaim().upper(), exclaim(self: msg))
```

```
'HELLO' 'HELLO!' 'hello!'
```

## Two aliases of the same type are different namespaces

```lift
type Celsius = Flt;
type Fahrenheit = Flt;

function Celsius.to_fahrenheit(): Fahrenheit {
    self * 1.8 + 32.0
};

function Fahrenheit.to_celsius(): Celsius {
    (self - 32.0) / 1.8
};

let temp_c: Celsius = 20.0;
let temp_f: Fahrenheit = temp_c.to_fahrenheit();
output(temp_c, temp_f, temp_f.to_celsius())
```

```
20 68 20
```

Calling `to_fahrenheit` on a `Fahrenheit` value, or on a plain `Flt`, is a
compile error. The error names the type that does have the method:

```lift
type Celsius = Flt;
function Celsius.to_fahrenheit(): Flt { self * 1.8 + 32.0 };
let plain: Flt = 20.0;
output(plain.to_fahrenheit())
```

```
Name Error: line 4, col 8: no method 'to_fahrenheit' on type Flt; a method 'to_fahrenheit' exists on type Celsius
```

## Methods on structs and built-in types

```lift
type Point = struct(x: Int, y: Int);
function Point.sum(): Int { self.x + self.y };
function Point.scaled(k: Int): Point { Point(x: self.x * k, y: self.y * k) };

function Int.double(): Int { self * 2 };
function Bool.flip(): Bool { not self };

let p = Point(x: 1, y: 2);
output(p.sum(), p.scaled(k: 3), sum(self: p), 4.double(), true.flip())
```

```
3 Point { x: 3, y: 6 } 3 8 false
```

## How lookup works

For a receiver of type `T`, the checker builds the list of namespaces to
search, most specific first (`semantic::method_namespace`):

1. If `T` is an alias, the alias's own name, then each alias it chains
   through (`type C = B; type B = A; type A = Int` searches `C`, `B`, `A`).
2. A struct's own name (structs are nominal; the search stops there).
3. The built-in namespace of the underlying type (`Str`, `List`, `Map`,
   `Int`, …), where the built-in methods and user methods on built-in types
   live.

The method `m` resolves to `"{namespace}.m"` for the first namespace that
defines it. Aliases may chain to any depth; a cycle (`type A = B; type B =
A`) is a compile error.

Built-in methods whose result is an element of the receiver keep the
element's alias: `first()` on a `List of Name` has type `Name`, so `Name`'s
methods are callable on it. Built-ins that return a *new collection*
(`slice`, `reverse`, `split`, `keys`, `values`) return the underlying
collection type, not the receiver's alias; see
[COLLECTION_TYPE_ALIAS_METHODS.md](COLLECTION_TYPE_ALIAS_METHODS.md).

## Domain examples

```lift
type Age = Int;

function Age.is_adult(): Bool { self >= 18 };
function Age.is_senior(): Bool { self >= 65 };

let age: Age = 25;
if age.is_adult() { output('You can vote!') };
output(age.is_senior())
```

```
'You can vote!'
false
```

```lift
type PersonName = Str;

function PersonName.formal_greeting(): Str { 'Dear ' + self + ',' };
function PersonName.casual_greeting(): Str { 'Hey ' + self + '!' };

let name: PersonName = 'Alice';
output(name.formal_greeting());
output(name.casual_greeting())
```

```
'Dear Alice,'
'Hey Alice!'
```

## Limits

- A method name must be an identifier, so reserved words (`len`, `of`,
  `to`, …) cannot be method names.
- There is no overloading: one method name per namespace.
- No generic methods or `Self` type: a method declared on `Names` (an alias
  of `List of Str`) is not found on a `List of Str` produced by `slice`.

Both backends implement these rules identically; the corpus programs that
cover them are listed in [`../tests/README.md`](../tests/README.md).
