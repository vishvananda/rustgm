// The operand of `-` and `!` takes the expectation of the whole expression.
// An operand that coerces its result to it (a block, `if`, `match`, `loop`
// or `?`) gets its type there, before the operator is selected.
// enum-ordinalize-derive 4.3.2 negates a parsed discriminant as `negated` does.
use std::fmt::Display;
use std::ops::{Neg, Not};
use std::str::FromStr;

#[derive(Clone, Copy, Debug)]
struct Level(i64);

impl Neg for Level {
    type Output = Level;
    fn neg(self) -> Level {
        Level(-self.0)
    }
}

impl FromStr for Level {
    type Err = String;
    fn from_str(text: &str) -> Result<Level, String> {
        text.parse::<i64>().map(Level).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Debug)]
struct Mask(u8);

impl Not for Mask {
    type Output = Mask;
    fn not(self) -> Mask {
        Mask(!self.0)
    }
}

impl Default for Mask {
    fn default() -> Mask {
        Mask(0x0f)
    }
}

fn parse<N: FromStr>(text: &str) -> Result<N, String>
where
    N::Err: Display,
{
    text.parse::<N>().map_err(|error| format!("{error}"))
}

fn negated(text: &str) -> Result<Level, String> {
    let mut counter = Level(0);
    if !text.is_empty() {
        counter = -parse(text).map_err(|error| format!("bad {text}: {error}"))?;
    }
    Ok(counter)
}

fn main() {
    let first = negated("7");
    let second = negated("x");
    let empty = negated("");
    let block: Level = -{ parse("5").unwrap() };
    let mask: Mask = !match first.is_ok() {
        true => Default::default(),
        false => Default::default(),
    };
    let looped: Level = -loop {
        break parse("3").unwrap();
    };
    let chosen: Level = -if second.is_err() { parse("9").unwrap() } else { parse("1").unwrap() };
    println!("{first:?} {second:?} {empty:?} {} {} {} {}", block.0, mask.0, looped.0, chosen.0);
}
