//! Representation-independent set algebra shared by static checking and both
//! execution backends. Integer sets are compact even for the entire Int domain.
use std::collections::BTreeSet;
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntSet(pub Vec<(i64, i64)>);

impl IntSet {
    pub fn interval(lo: i64, hi: i64) -> Self {
        Self(if lo <= hi { vec![(lo, hi)] } else { vec![] })
    }

    pub fn contains(&self, n: i64) -> bool {
        let i = self.0.partition_point(|&(lo, _)| lo <= n);
        i > 0 && n <= self.0[i - 1].1
    }

    pub fn union(&self, other: &Self) -> Self {
        let mut ranges = self.0.clone();
        ranges.extend_from_slice(&other.0);
        ranges.sort_unstable();
        let mut result: Vec<(i64, i64)> = Vec::new();
        for (lo, hi) in ranges {
            if let Some(last) = result.last_mut() {
                if lo as i128 <= last.1 as i128 + 1 {
                    last.1 = last.1.max(hi);
                    continue;
                }
            }
            result.push((lo, hi));
        }
        Self(result)
    }

    pub fn intersection(&self, other: &Self) -> Self {
        let (mut i, mut j) = (0, 0);
        let mut result = Vec::new();
        while i < self.0.len() && j < other.0.len() {
            let (a, b) = self.0[i];
            let (c, d) = other.0[j];
            if a.max(c) <= b.min(d) {
                result.push((a.max(c), b.min(d)));
            }
            if b < d {
                i += 1;
            } else {
                j += 1;
            }
        }
        Self(result)
    }

    pub fn difference(&self, other: &Self) -> Self {
        let mut result = Vec::new();
        for &(lo, hi) in &self.0 {
            // i128 sentinels avoid wrapping at either end of Int.
            let mut cursor = lo as i128;
            for &(a, b) in &other.0 {
                if (b as i128) < cursor {
                    continue;
                }
                if a > hi {
                    break;
                }
                if a as i128 > cursor {
                    result.push((cursor as i64, (a as i128 - 1).min(hi as i128) as i64));
                }
                cursor = cursor.max(b as i128 + 1);
                if cursor > hi as i128 {
                    break;
                }
            }
            if cursor <= hi as i128 {
                result.push((cursor as i64, hi));
            }
        }
        Self(result)
    }

    pub fn is_subset(&self, other: &Self) -> bool {
        self.difference(other).0.is_empty()
    }

    pub fn len(&self) -> Result<i64, String> {
        let n: i128 = self.0.iter().map(|&(a, b)| b as i128 - a as i128 + 1).sum();
        i64::try_from(n).map_err(|_| "set cardinality does not fit Int".to_owned())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for IntSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "set [")?;
        for (i, (lo, hi)) in self.0.iter().enumerate() {
            if i > 0 {
                write!(f, ", ")?;
            }
            if lo == hi {
                write!(f, "{lo}")?;
            } else {
                write!(f, "{lo}..{hi}")?;
            }
        }
        write!(f, "]")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetValue {
    Int(IntSet),
    Str(BTreeSet<String>),
    Bool(BTreeSet<bool>),
}

impl SetValue {
    pub fn algebra(&self, other: &Self, op: &crate::syntax::Operator) -> Result<Self, String> {
        use crate::syntax::Operator::*;
        macro_rules! finite {
            ($a:expr, $b:expr, $variant:ident) => {
                Self::$variant(match op {
                    Union => $a.union($b).cloned().collect(),
                    Intersection => $a.intersection($b).cloned().collect(),
                    Difference => $a.difference($b).cloned().collect(),
                    _ => return Err("invalid set operator".into()),
                })
            };
        }
        Ok(match (self, other) {
            (Self::Int(a), Self::Int(b)) => Self::Int(match op {
                Union => a.union(b),
                Intersection => a.intersection(b),
                Difference => a.difference(b),
                _ => return Err("invalid set operator".into()),
            }),
            (Self::Str(a), Self::Str(b)) => finite!(a, b, Str),
            (Self::Bool(a), Self::Bool(b)) => finite!(a, b, Bool),
            _ => return Err("set operands must have the same base member type".into()),
        })
    }

    pub fn is_subset(&self, other: &Self) -> Result<bool, String> {
        Ok(self
            .algebra(other, &crate::syntax::Operator::Difference)?
            .is_empty())
    }

    pub fn len(&self) -> Result<i64, String> {
        match self {
            Self::Int(s) => s.len(),
            Self::Str(s) => Ok(s.len() as i64),
            Self::Bool(s) => Ok(s.len() as i64),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Int(s) => s.is_empty(),
            Self::Str(s) => s.is_empty(),
            Self::Bool(s) => s.is_empty(),
        }
    }
}

impl fmt::Display for SetValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Int(s) = self {
            return s.fmt(f);
        }
        write!(f, "set [")?;
        let members: Vec<String> = match self {
            Self::Str(s) => s.iter().map(|s| format!("'{s}'")).collect(),
            Self::Bool(s) => s.iter().map(ToString::to_string).collect(),
            _ => unreachable!(),
        };
        write!(f, "{}]", members.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn algebra_matches_small_exhaustive_membership() {
        for a in -3..=3 {
            for b in -3..=3 {
                for c in -3..=3 {
                    for d in -3..=3 {
                        let x = IntSet::interval(a, b);
                        let y = IntSet::interval(c, d);
                        for n in -4..=4 {
                            assert_eq!(x.union(&y).contains(n), x.contains(n) || y.contains(n));
                            assert_eq!(
                                x.intersection(&y).contains(n),
                                x.contains(n) && y.contains(n)
                            );
                            assert_eq!(
                                x.difference(&y).contains(n),
                                x.contains(n) && !y.contains(n)
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn full_integer_universe_and_boundaries() {
        let all = IntSet::interval(i64::MIN, i64::MAX);
        assert!(all.len().is_err());
        assert_eq!(all.difference(&all), IntSet::default());
        let ends =
            IntSet::interval(i64::MIN, i64::MIN).union(&IntSet::interval(i64::MAX, i64::MAX));
        assert_eq!(
            all.difference(&IntSet::interval(i64::MIN + 1, i64::MAX - 1)),
            ends
        );
        assert!(IntSet::default().is_subset(&all));
    }
}
