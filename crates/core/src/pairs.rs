//! A list of number pairs. It is a plain linked list because that is the easiest shape to prove.
use alloc::boxed::Box;

pub enum Pairs {
    Nil,
    Cons(u64, u64, Box<Pairs>),
}

/// Is this exact pair in the list?
pub fn has(p: &Pairs, a: u64, b: u64) -> bool {
    match p {
        Pairs::Nil => false,
        Pairs::Cons(x, y, rest) => {
            if *x == a && *y == b {
                true
            } else {
                has(rest, a, b)
            }
        }
    }
}

/// Is there any pair that starts with `a`?
pub fn has_first(p: &Pairs, a: u64) -> bool {
    match p {
        Pairs::Nil => false,
        Pairs::Cons(x, _, rest) => {
            if *x == a {
                true
            } else {
                has_first(rest, a)
            }
        }
    }
}

/// Remove this exact pair, wherever it appears.
pub fn remove(p: Pairs, a: u64, b: u64) -> Pairs {
    match p {
        Pairs::Nil => Pairs::Nil,
        Pairs::Cons(x, y, rest) => {
            let r = remove(*rest, a, b);
            if x == a && y == b {
                r
            } else {
                Pairs::Cons(x, y, Box::new(r))
            }
        }
    }
}

/// Remove every pair that starts with `a`.
pub fn remove_first(p: Pairs, a: u64) -> Pairs {
    match p {
        Pairs::Nil => Pairs::Nil,
        Pairs::Cons(x, y, rest) => {
            let r = remove_first(*rest, a);
            if x == a {
                r
            } else {
                Pairs::Cons(x, y, Box::new(r))
            }
        }
    }
}

pub fn add(p: Pairs, a: u64, b: u64) -> Pairs {
    Pairs::Cons(a, b, Box::new(p))
}
