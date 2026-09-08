//! Runtime values of the tree-walking interpreter, the call frames that
//! hold them, and the operations on them that need no evaluation context:
//! display, structural equality, the binary operators, indexing and the
//! built-in methods.
//!
//! A [`Value`] is small and cheap to clone: collections, strings, structs and
//! closures are reference counted. Lists, maps and strings are immutable, so
//! sharing them is invisible; a struct is shared deliberately, because struct
//! values have reference semantics (docs/SEMANTICS.md).
//!
//! Every operation here reports failure as a plain message. The interpreter
//! attaches the source position of the expression being evaluated.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use crate::runtime::{char_substring, checked_range};
use crate::syntax::{BuiltinMethod, Function, KeyData, LiteralData, Operator};

/// A runtime value.
#[derive(Clone, Debug)]
pub enum Value {
    Set(Rc<crate::sets::SetValue>),
    Int(i64),
    Flt(f64),
    Bool(bool),
    Str(Rc<str>),
    List(Rc<Vec<Value>>),
    /// Entries are kept in key order, which is the display and
    /// `keys()`/`values()` order.
    Map(Rc<BTreeMap<KeyData, Value>>),
    Struct(Rc<StructValue>),
    Range(i64, i64),
    Fn(Rc<Closure>),
    /// The absence of a value: the result of statements, `while`, `output`
    /// and an `if` without `else`.
    Unit,
}

/// A struct value. Field assignment mutates it in place, and every binding
/// that shares the `Rc` sees the change.
#[derive(Debug)]
pub struct StructValue {
    pub type_name: Rc<str>,
    /// Fields in the order the struct type declares them.
    pub fields: RefCell<Vec<(Rc<str>, Value)>>,
}

impl StructValue {
    pub fn new(type_name: &str, fields: Vec<(Rc<str>, Value)>) -> Self {
        Self {
            type_name: type_name.into(),
            fields: RefCell::new(fields),
        }
    }

    pub fn get(&self, field: &str) -> Option<Value> {
        self.fields
            .borrow()
            .iter()
            .find(|(name, _)| &**name == field)
            .map(|(_, value)| value.clone())
    }

    /// Overwrite `field`; `false` if the struct has no such field.
    pub fn set(&self, field: &str, value: Value) -> bool {
        let mut fields = self.fields.borrow_mut();
        match fields.iter_mut().find(|(name, _)| &**name == field) {
            Some(slot) => {
                slot.1 = value;
                true
            }
            None => false,
        }
    }
}

/// A function value: the function's code plus the environment it was
/// created in, which is where its free variables are looked up.
pub struct Closure {
    pub func: Rc<Function>,
    /// The scope the function's parameters live in.
    pub scope: usize,
    pub env: Rc<Frame>,
}

impl fmt::Debug for Closure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Value::Fn(Rc::new(self.shallow_clone())))
    }
}

impl Closure {
    fn shallow_clone(&self) -> Closure {
        Closure {
            func: Rc::clone(&self.func),
            scope: self.scope,
            env: Rc::clone(&self.env),
        }
    }
}

/// The activation of one lexical scope: a slot per symbol the scope
/// declares, and the frame of the enclosing scope.
///
/// The analyser gave every variable an index `(scope, slot)`. A block entry
/// and a function call each create a frame for their scope; a variable is
/// read from the nearest frame on the chain for its scope. Because a call's
/// frame is chained to the closure's environment (the frame the function was
/// defined in) rather than the caller's, the chain always mirrors lexical
/// nesting, which gives lexical scoping, recursion and closures for free.
#[derive(Debug)]
pub struct Frame {
    scope: usize,
    slots: RefCell<Vec<Value>>,
    parent: Option<Rc<Frame>>,
}

impl Frame {
    /// A frame for `scope` with `slots` slots, all `Unit` until assigned.
    pub fn new(scope: usize, slots: usize, parent: Option<Rc<Frame>>) -> Rc<Frame> {
        Rc::new(Frame {
            scope,
            slots: RefCell::new(vec![Value::Unit; slots]),
            parent,
        })
    }

    pub fn scope(&self) -> usize {
        self.scope
    }

    /// Make sure the frame has at least `slots` slots. The program scope
    /// grows as a REPL session declares more names.
    pub fn reserve(&self, slots: usize) {
        let mut current = self.slots.borrow_mut();
        if current.len() < slots {
            current.resize(slots, Value::Unit);
        }
    }

    /// The nearest frame on the chain for `scope`.
    fn frame_for(&self, scope: usize) -> Option<&Frame> {
        let mut frame = self;
        loop {
            if frame.scope == scope {
                return Some(frame);
            }
            frame = frame.parent.as_deref()?;
        }
    }

    /// The value of the variable at `index`, or `None` if no frame on the
    /// chain belongs to its scope or the slot was never created.
    pub fn get(&self, index: (usize, usize)) -> Option<Value> {
        self.frame_for(index.0)?
            .slots
            .borrow()
            .get(index.1)
            .cloned()
    }

    /// Store into the variable at `index`; `false` if no frame on the chain
    /// belongs to its scope. The slot is created if needed.
    pub fn set(&self, index: (usize, usize), value: Value) -> bool {
        match self.frame_for(index.0) {
            Some(frame) => {
                frame.set_slot(index.1, value);
                true
            }
            None => false,
        }
    }

    /// Store into `slot` of this frame, creating it if needed.
    pub fn set_slot(&self, slot: usize, value: Value) {
        let mut slots = self.slots.borrow_mut();
        if slot >= slots.len() {
            slots.resize(slot + 1, Value::Unit);
        }
        slots[slot] = value;
    }
}

// ----- Conversions -----------------------------------------------------------

impl From<&LiteralData> for Value {
    fn from(literal: &LiteralData) -> Value {
        match literal {
            LiteralData::Int(i) => Value::Int(*i),
            LiteralData::Flt(x) => Value::Flt(*x),
            LiteralData::Bool(b) => Value::Bool(*b),
            LiteralData::Str(s) => Value::Str(Rc::clone(s)),
        }
    }
}

impl From<&KeyData> for Value {
    fn from(key: &KeyData) -> Value {
        match key {
            KeyData::Int(i) => Value::Int(*i),
            KeyData::Bool(b) => Value::Bool(*b),
            KeyData::Str(s) => Value::Str(Rc::clone(s)),
        }
    }
}

impl From<String> for Value {
    fn from(s: String) -> Value {
        Value::Str(s.into())
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Value::Str(s.into())
    }
}

impl Value {
    /// This value as a map key; `None` for the types that cannot be keys.
    pub fn to_key(&self) -> Option<KeyData> {
        match self {
            Value::Int(i) => Some(KeyData::Int(*i)),
            Value::Bool(b) => Some(KeyData::Bool(*b)),
            Value::Str(s) => Some(KeyData::Str(Rc::clone(s))),
            _ => None,
        }
    }

    pub fn list(items: Vec<Value>) -> Value {
        Value::List(Rc::new(items))
    }

    /// The name of this value's kind, for messages.
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Set(_) => "Set",
            Value::Int(_) => "Int",
            Value::Flt(_) => "Flt",
            Value::Bool(_) => "Bool",
            Value::Str(_) => "Str",
            Value::List(_) => "List",
            Value::Map(_) => "Map",
            Value::Struct(_) => "struct",
            Value::Range(..) => "Range",
            Value::Fn(_) => "function",
            Value::Unit => "Unit",
        }
    }
}

// ----- Display ---------------------------------------------------------------

/// The text `output` prints and the REPL shows: `'str'` in quotes, `[1,2]`,
/// `{'a':1,'b':2}` in key order, `Person { age: 30, name: 'Al' }` with the
/// fields sorted by name, `1..10`, `<fn(Int): Int>`, `Unit`.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Set(s) => write!(f, "{s}"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Flt(x) => write!(f, "{x}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Str(s) => write!(f, "'{s}'"),
            Value::List(items) => {
                write!(f, "[")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Value::Map(entries) => {
                write!(f, "{{")?;
                for (i, (key, value)) in entries.iter().enumerate() {
                    if i > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{key}:{value}")?;
                }
                write!(f, "}}")
            }
            Value::Struct(s) => {
                // Both backends print the fields sorted by name today
                // (`Person { age: 30, name: 'Alice' }`); the value itself
                // keeps declaration order.
                let fields = s.fields.borrow();
                let mut sorted: Vec<&(Rc<str>, Value)> = fields.iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                write!(f, "{} {{ ", s.type_name)?;
                for (i, (name, value)) in sorted.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{name}: {value}")?;
                }
                write!(f, " }}")
            }
            Value::Range(start, end) => write!(f, "{start}..{end}"),
            Value::Fn(closure) => {
                write!(f, "<fn(")?;
                for (i, param) in closure.func.params.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}: {}", param.name, param.data_type)?;
                }
                write!(f, "): {}>", closure.func.return_type)
            }
            Value::Unit => write!(f, "Unit"),
        }
    }
}

// ----- Equality --------------------------------------------------------------

/// Structural equality, the meaning of `=` (docs/SEMANTICS.md): numbers by
/// value (an `Int` and a `Flt` compare numerically, floats with IEEE `==`),
/// strings by content, lists element-wise, maps entry-wise, ranges by their
/// bounds, structs by type and field by field. Two function values are equal
/// only if they are the same closure.
pub fn equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Set(a), Value::Set(b)) => a == b,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Flt(x), Value::Flt(y)) => x == y,
        (Value::Int(x), Value::Flt(y)) => (*x as f64) == *y,
        (Value::Flt(x), Value::Int(y)) => *x == (*y as f64),
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::List(x), Value::List(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| equals(p, q))
        }
        (Value::Map(x), Value::Map(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, p)| y.get(key).is_some_and(|q| equals(p, q)))
        }
        (Value::Struct(x), Value::Struct(y)) => {
            if Rc::ptr_eq(x, y) {
                return true;
            }
            if x.type_name != y.type_name {
                return false;
            }
            let (xs, ys) = (x.fields.borrow(), y.fields.borrow());
            xs.len() == ys.len()
                && xs.iter().all(|(name, p)| {
                    ys.iter()
                        .find(|(other, _)| other == name)
                        .is_some_and(|(_, q)| equals(p, q))
                })
        }
        (Value::Range(s1, e1), Value::Range(s2, e2)) => {
            crate::sets::IntSet::interval(*s1, *e1) == crate::sets::IntSet::interval(*s2, *e2)
        }
        (Value::Range(a, b), Value::Set(s)) | (Value::Set(s), Value::Range(a, b)) => {
            matches!(&**s, crate::sets::SetValue::Int(s) if *s == crate::sets::IntSet::interval(*a,*b))
        }
        (Value::Fn(x), Value::Fn(y)) => Rc::ptr_eq(x, y),
        (Value::Unit, Value::Unit) => true,
        _ => false,
    }
}

/// `==` on values is the language's structural equality, see [`equals`].
impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        equals(self, other)
    }
}

// ----- Operators -------------------------------------------------------------

/// Apply a binary operator to two evaluated operands. `and`/`or` are not
/// handled here: they short-circuit, so the interpreter evaluates them.
///
/// Integer arithmetic wraps; integer division by zero is an error; `Int` and
/// `Flt` mix in arithmetic and ordering, giving `Flt`.
pub fn binary_op(op: &Operator, left: &Value, right: &Value) -> Result<Value, String> {
    if matches!(
        op,
        Operator::Union | Operator::Intersection | Operator::Difference | Operator::Subset
    ) {
        let borrow = |v: &Value| -> Result<std::borrow::Cow<'_, crate::sets::SetValue>, String> {
            Ok(std::borrow::Cow::Owned(to_set(v, None)?))
        };
        let a = if let Value::Set(s) = left {
            std::borrow::Cow::Borrowed(&**s)
        } else {
            borrow(left)?
        };
        let b = if let Value::Set(s) = right {
            std::borrow::Cow::Borrowed(&**s)
        } else {
            borrow(right)?
        };
        return if matches!(op, Operator::Subset) {
            Ok(Value::Bool(a.is_subset(&b)?))
        } else {
            Ok(Value::Set(Rc::new(a.algebra(&b, op)?)))
        };
    }
    if matches!(op, Operator::In | Operator::NotIn) {
        let found = match right {
            Value::List(xs) => xs.contains(left),
            Value::Map(m) => left.to_key().is_some_and(|k| m.contains_key(&k)),
            Value::Range(a, b) => matches!(left, Value::Int(n) if a <= n && n <= b),
            Value::Set(s) => match (&**s, left) {
                (crate::sets::SetValue::Int(s), Value::Int(n)) => s.contains(*n),
                (crate::sets::SetValue::Str(s), Value::Str(n)) => s.contains(n.as_ref()),
                (crate::sets::SetValue::Bool(s), Value::Bool(n)) => s.contains(n),
                _ => false,
            },
            _ => return Err("membership requires a collection".into()),
        };
        return Ok(Value::Bool(found != matches!(op, Operator::NotIn)));
    }
    use Operator::{Add, Div, Eq, Gt, Gte, Lt, Lte, Mul, Neq, Sub};
    use Value::{Bool, Flt, Int, Str};
    let value = match (op, left, right) {
        (Add, Int(l), Int(r)) => Int(l.wrapping_add(*r)),
        (Sub, Int(l), Int(r)) => Int(l.wrapping_sub(*r)),
        (Mul, Int(l), Int(r)) => Int(l.wrapping_mul(*r)),
        (Div, Int(_), Int(0)) => return Err("Division by zero".to_string()),
        (Div, Int(l), Int(r)) => Int(l.wrapping_div(*r)),
        (Add, Str(l), Str(r)) => {
            let mut s = String::with_capacity(l.len() + r.len());
            s.push_str(l);
            s.push_str(r);
            Str(s.into())
        }
        (Add | Sub | Mul | Div, _, _) => {
            let (l, r) = (as_float(left)?, as_float(right)?);
            Flt(match op {
                Add => l + r,
                Sub => l - r,
                Mul => l * r,
                _ => l / r,
            })
        }
        (Gt | Lt | Gte | Lte, _, _) => {
            let (l, r) = (as_float(left)?, as_float(right)?);
            Bool(match op {
                Gt => l > r,
                Lt => l < r,
                Gte => l >= r,
                _ => l <= r,
            })
        }
        (Eq, _, _) => Bool(equals(left, right)),
        (Neq, _, _) => Bool(!equals(left, right)),
        (Operator::Range, Int(start), Int(end)) => Value::Range(*start, *end),
        _ => {
            return Err(format!(
                "internal error: cannot apply `{}` to {} and {}",
                crate::semantic::op_symbol(op),
                left.kind(),
                right.kind()
            ))
        }
    };
    Ok(value)
}

/// A number as `f64`, for mixed `Int`/`Flt` operations.
fn as_float(value: &Value) -> Result<f64, String> {
    match value {
        Value::Int(i) => Ok(*i as f64),
        Value::Flt(x) => Ok(*x),
        other => Err(format!(
            "internal error: expected a number, got {}",
            other.kind()
        )),
    }
}

/// `xs[i]` on a list (bounds-checked) or `m[k]` on a map (the key must be
/// present).
pub fn index(container: &Value, key: &Value) -> Result<Value, String> {
    match (container, key) {
        (Value::List(items), Value::Int(i)) => {
            if *i < 0 || *i as usize >= items.len() {
                return Err(format!(
                    "Index {i} out of bounds for list of length {}",
                    items.len()
                ));
            }
            Ok(items[*i as usize].clone())
        }
        (Value::List(_), other) => Err(format!(
            "internal error: list index must be an Int, got {}",
            other.kind()
        )),
        (Value::Map(entries), key) => {
            let key = key
                .to_key()
                .ok_or_else(|| "Map keys must be Int, Str or Bool".to_string())?;
            entries
                .get(&key)
                .cloned()
                .ok_or_else(|| format!("Key {key} not found in map"))
        }
        (other, _) => Err(format!("internal error: cannot index a {}", other.kind())),
    }
}

/// `len(x)`: characters of a string, elements of a list, entries of a map.
pub fn len(value: &Value) -> Result<i64, String> {
    match value {
        Value::Set(s) => s.len(),
        Value::Range(a, b) => crate::sets::IntSet::interval(*a, *b).len(),
        Value::Str(s) => Ok(s.chars().count() as i64),
        Value::List(items) => Ok(items.len() as i64),
        Value::Map(entries) => Ok(entries.len() as i64),
        other => Err(format!(
            "internal error: len() requires a string, list, or map, got {}",
            other.kind()
        )),
    }
}

pub(crate) fn to_set(
    value: &Value,
    element: Option<&crate::syntax::DataType>,
) -> Result<crate::sets::SetValue, String> {
    use crate::sets::{IntSet, SetValue};
    match value {
        Value::Set(s) => Ok((**s).clone()),
        Value::Range(a, b) => Ok(SetValue::Int(IntSet::interval(*a, *b))),
        Value::List(xs) => {
            let mut s = match xs.first() {
                Some(Value::Str(_)) => SetValue::Str(Default::default()),
                Some(Value::Bool(_)) => SetValue::Bool(Default::default()),
                None if matches!(element, Some(crate::syntax::DataType::Str)) => {
                    SetValue::Str(Default::default())
                }
                None if matches!(element, Some(crate::syntax::DataType::Bool)) => {
                    SetValue::Bool(Default::default())
                }
                _ => SetValue::Int(IntSet::default()),
            };
            for v in xs.iter() {
                match (&mut s, v) {
                    (SetValue::Int(s), Value::Int(n)) => *s = s.union(&IntSet::interval(*n, *n)),
                    (SetValue::Str(s), Value::Str(n)) => {
                        s.insert(n.to_string());
                    }
                    (SetValue::Bool(s), Value::Bool(n)) => {
                        s.insert(*n);
                    }
                    _ => return Err("unsupported set member type".into()),
                }
            }
            Ok(s)
        }
        _ => Err("set requires a list, range or set".into()),
    }
}

// ----- Built-in methods ------------------------------------------------------

/// Run a built-in method on `receiver` with `args` in the method's declared
/// parameter order.
///
/// The index rules of `substring`/`slice` are shared with the JIT runtime
/// through [`checked_range`] and [`char_substring`], so the two backends
/// agree on exactly which calls fail and with what message.
pub fn execute_builtin(
    method: &BuiltinMethod,
    receiver: &Value,
    args: &[Value],
) -> Result<Value, String> {
    use BuiltinMethod::*;
    match method {
        StrUpper => Ok(str_receiver(receiver, "upper")?.to_uppercase().into()),
        StrLower => Ok(str_receiver(receiver, "lower")?.to_lowercase().into()),
        StrSubstring => {
            let s = str_receiver(receiver, "substring")?;
            let (start, end) = two_int_args(args, "substring")?;
            Ok(char_substring(s, start, end)?.into())
        }
        StrContains => {
            let s = str_receiver(receiver, "contains")?;
            Ok(Value::Bool(s.contains(one_str_arg(args, "contains")?)))
        }
        StrTrim => Ok(str_receiver(receiver, "trim")?.trim().into()),
        StrSplit => {
            let s = str_receiver(receiver, "split")?;
            let delimiter = one_str_arg(args, "split")?;
            if delimiter.is_empty() {
                return Err("split() delimiter must not be empty".to_string());
            }
            Ok(Value::list(s.split(delimiter).map(Value::from).collect()))
        }
        StrReplace => {
            let s = str_receiver(receiver, "replace")?;
            let (old, new) = two_str_args(args, "replace")?;
            Ok(s.replace(old, new).into())
        }
        StrStartsWith => {
            let s = str_receiver(receiver, "starts_with")?;
            Ok(Value::Bool(
                s.starts_with(one_str_arg(args, "starts_with")?),
            ))
        }
        StrEndsWith => {
            let s = str_receiver(receiver, "ends_with")?;
            Ok(Value::Bool(s.ends_with(one_str_arg(args, "ends_with")?)))
        }
        StrIsEmpty => Ok(Value::Bool(str_receiver(receiver, "is_empty")?.is_empty())),

        ListFirst => list_receiver(receiver, "first")?
            .first()
            .cloned()
            .ok_or_else(|| "first() called on empty list".to_string()),
        ListLast => list_receiver(receiver, "last")?
            .last()
            .cloned()
            .ok_or_else(|| "last() called on empty list".to_string()),
        ListContains => {
            let items = list_receiver(receiver, "contains")?;
            let item = one_arg(args, "contains")?;
            Ok(Value::Bool(items.iter().any(|elem| equals(elem, item))))
        }
        ListSlice => {
            let items = list_receiver(receiver, "slice")?;
            let (start, end) = two_int_args(args, "slice")?;
            let (start, end) = checked_range("slice", start, end, items.len())?;
            Ok(Value::list(items[start..end].to_vec()))
        }
        ListReverse => {
            let mut reversed = list_receiver(receiver, "reverse")?.clone();
            reversed.reverse();
            Ok(Value::list(reversed))
        }
        ListJoin => {
            let items = list_receiver(receiver, "join")?;
            let separator = one_str_arg(args, "join")?;
            let mut parts: Vec<&str> = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Str(s) => parts.push(s),
                    _ => return Err("join() can only be called on lists of strings".to_string()),
                }
            }
            Ok(parts.join(separator).into())
        }
        ListIsEmpty => Ok(Value::Bool(list_receiver(receiver, "is_empty")?.is_empty())),
        ListAppend => {
            let mut xs = list_receiver(receiver, "append")?.clone();
            xs.push(one_arg(args, "append")?.clone());
            Ok(Value::list(xs))
        }
        ListConcat => {
            let mut xs = list_receiver(receiver, "concat")?.clone();
            xs.extend(
                list_receiver(one_arg(args, "concat")?, "concat")?
                    .iter()
                    .cloned(),
            );
            Ok(Value::list(xs))
        }
        ListUpdated => {
            let mut xs = list_receiver(receiver, "updated")?.clone();
            let Value::Int(i) = args[0] else {
                return Err("updated index must be Int".into());
            };
            if i < 0 || i as usize >= xs.len() {
                return Err(format!(
                    "Index {i} out of bounds for list of length {}",
                    xs.len()
                ));
            }
            xs[i as usize] = args[1].clone();
            Ok(Value::list(xs))
        }

        MapKeys => Ok(Value::list(
            map_receiver(receiver, "keys")?
                .keys()
                .map(Value::from)
                .collect(),
        )),
        MapValues => Ok(Value::list(
            map_receiver(receiver, "values")?
                .values()
                .cloned()
                .collect(),
        )),
        MapContainsKey => {
            let entries = map_receiver(receiver, "contains_key")?;
            let key = one_arg(args, "contains_key")?
                .to_key()
                .ok_or_else(|| "contains_key() key must be Int, Str, or Bool".to_string())?;
            Ok(Value::Bool(entries.contains_key(&key)))
        }
        MapIsEmpty => Ok(Value::Bool(map_receiver(receiver, "is_empty")?.is_empty())),
        MapWith | MapWithout => {
            let mut entries = map_receiver(receiver, "with/without")?.clone();
            let key = args[0]
                .to_key()
                .ok_or_else(|| "invalid map key".to_string())?;
            if matches!(method, MapWith) {
                entries.insert(key, args[1].clone());
            } else {
                entries.remove(&key);
            }
            Ok(Value::Map(Rc::new(entries)))
        }
    }
}

fn str_receiver<'a>(receiver: &'a Value, method: &str) -> Result<&'a str, String> {
    match receiver {
        Value::Str(s) => Ok(s),
        _ => Err(format!("{method}() can only be called on strings")),
    }
}

fn list_receiver<'a>(receiver: &'a Value, method: &str) -> Result<&'a Vec<Value>, String> {
    match receiver {
        Value::List(items) => Ok(items),
        _ => Err(format!("{method}() can only be called on lists")),
    }
}

fn map_receiver<'a>(
    receiver: &'a Value,
    method: &str,
) -> Result<&'a BTreeMap<KeyData, Value>, String> {
    match receiver {
        Value::Map(entries) => Ok(entries),
        _ => Err(format!("{method}() can only be called on maps")),
    }
}

fn one_arg<'a>(args: &'a [Value], method: &str) -> Result<&'a Value, String> {
    match args {
        [arg] => Ok(arg),
        _ => Err(format!("{method}() requires exactly 1 argument")),
    }
}

fn one_str_arg<'a>(args: &'a [Value], method: &str) -> Result<&'a str, String> {
    match one_arg(args, method)? {
        Value::Str(s) => Ok(s),
        _ => Err(format!("{method}() requires a string argument")),
    }
}

fn two_str_args<'a>(args: &'a [Value], method: &str) -> Result<(&'a str, &'a str), String> {
    match args {
        [Value::Str(a), Value::Str(b)] => Ok((a, b)),
        [_, _] => Err(format!("{method}() requires two string arguments")),
        _ => Err(format!("{method}() requires exactly 2 arguments")),
    }
}

fn two_int_args(args: &[Value], method: &str) -> Result<(i64, i64), String> {
    match args {
        [Value::Int(a), Value::Int(b)] => Ok((*a, *b)),
        [_, _] => Err(format!("{method}() requires integer arguments")),
        _ => Err(format!("{method}() requires exactly 2 arguments")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int_list(items: &[i64]) -> Value {
        Value::list(items.iter().map(|i| Value::Int(*i)).collect())
    }

    #[test]
    fn display_formats() {
        assert_eq!(Value::Int(-3).to_string(), "-3");
        assert_eq!(Value::Flt(7.0).to_string(), "7");
        assert_eq!(Value::Flt(2.5).to_string(), "2.5");
        assert_eq!(Value::Bool(true).to_string(), "true");
        assert_eq!(Value::from("it's").to_string(), "'it's'");
        assert_eq!(int_list(&[1, 2, 3]).to_string(), "[1,2,3]");
        assert_eq!(Value::Range(1, 10).to_string(), "1..10");
        assert_eq!(Value::Unit.to_string(), "Unit");

        let mut entries = BTreeMap::new();
        entries.insert(KeyData::Str("b".into()), Value::Int(1));
        entries.insert(KeyData::Str("a".into()), Value::Int(2));
        assert_eq!(Value::Map(Rc::new(entries)).to_string(), "{'a':2,'b':1}");

        let person = StructValue::new(
            "Person",
            vec![
                ("name".into(), Value::from("Alice")),
                ("age".into(), Value::Int(30)),
            ],
        );
        assert_eq!(
            Value::Struct(Rc::new(person)).to_string(),
            "Person { age: 30, name: 'Alice' }"
        );
    }

    #[test]
    fn equality_is_structural_and_numeric_across_int_and_flt() {
        assert!(equals(&Value::Int(1), &Value::Flt(1.0)));
        assert!(!equals(&Value::Int(1), &Value::Flt(1.5)));
        assert!(equals(&int_list(&[1, 2]), &int_list(&[1, 2])));
        assert!(!equals(&int_list(&[1, 2]), &int_list(&[1, 2, 3])));
        assert!(equals(&Value::Range(1, 2), &Value::Range(1, 2)));
        assert!(!equals(&Value::Range(1, 2), &Value::Range(1, 3)));
        assert!(!equals(&Value::Int(1), &Value::from("1")));
    }

    #[test]
    fn integer_arithmetic_wraps_and_rejects_division_by_zero() {
        let max = Value::Int(i64::MAX);
        assert_eq!(
            binary_op(&Operator::Add, &max, &Value::Int(1)).unwrap(),
            Value::Int(i64::MIN)
        );
        assert_eq!(
            binary_op(&Operator::Div, &Value::Int(7), &Value::Int(0)),
            Err("Division by zero".to_string())
        );
        assert_eq!(
            binary_op(&Operator::Div, &Value::Int(7), &Value::Flt(2.0)).unwrap(),
            Value::Flt(3.5)
        );
    }

    #[test]
    fn frames_resolve_by_scope_along_the_chain() {
        let globals = Frame::new(0, 1, None);
        globals.set_slot(0, Value::Int(1));
        let inner = Frame::new(3, 2, Some(Rc::clone(&globals)));
        inner.set_slot(1, Value::Int(2));
        assert_eq!(inner.get((0, 0)), Some(Value::Int(1)));
        assert_eq!(inner.get((3, 1)), Some(Value::Int(2)));
        assert_eq!(inner.get((7, 0)), None);
        assert!(inner.set((0, 0), Value::Int(5)));
        assert_eq!(globals.get((0, 0)), Some(Value::Int(5)));
        assert!(!inner.set((7, 0), Value::Unit));
    }
}
