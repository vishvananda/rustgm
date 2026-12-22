// The layouts of default-representation types in a whole graph
// (src/types/compactlayout.rs): their sizes are rustc's, and every way a
// value is made, read, changed, moved, dropped or evaluated agrees on
// where its fields and its variant are.
#![allow(dead_code)]
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::convert::Infallible;
use std::fmt::Debug;
use std::hint::black_box;
use std::mem::{discriminant, offset_of, size_of, transmute};
use std::ops::ControlFlow;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
struct Reorder(u8, u32, u8);
#[derive(Clone, Debug, PartialEq)]
struct Reorder2(u8, u64, u16, u32);
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tag8 {
    A(u8),
    B(u8),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tag16 {
    A(u16),
    B,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tag32 {
    A(u32),
    B(u32, u32),
    C,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tag64 {
    A(u64),
    B,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mixed {
    A(u8, u32),
    B(u16),
    C(u8, u8, u32),
}
/// As large with a tag as over the pointer's niche: the tag, which leaves
/// more values for an outer enum.
#[derive(Clone, Debug, PartialEq)]
enum NicheMulti {
    A(Box<u32>, u32),
    B(u32),
    C,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum NicheBool {
    A(bool),
    B,
    C,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Nested {
    A(Tag32),
    B,
    C,
}
/// Over the niche of the string's capacity; the last field beside it.
#[derive(Clone, Debug, PartialEq)]
enum Str {
    A(String),
    B,
    C,
    D(u32),
}
#[derive(Clone, Debug, PartialEq)]
enum Expr {
    Lit(u64),
    Bin(Box<Expr>, Box<Expr>, u8),
    Name(String),
    List(Vec<Expr>),
    Unit,
}
/// Discriminants that are not the variants' indices.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Signed {
    Low = -3,
    Zero = 0,
    High = 100,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Never {
    Some(u32),
    Not(Infallible),
}
/// Two variants with values beside one without.
#[derive(Clone, Debug, PartialEq)]
enum Three {
    Some(u32),
    Not(Infallible, ()),
    None,
}
/// An alignment keeps a variant without values.
#[repr(align(8))]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Aligned;
#[derive(Clone, Debug, PartialEq)]
enum Wide {
    Some(u8),
    Not(Infallible, Aligned),
}

macro_rules! sizes {
    ($($t:ty),* $(,)?) => {
        $(println!("{} {}x{}", stringify!($t), size_of::<$t>(), align_of::<$t>());)*
        $({
            const CONSTANT: usize = size_of::<$t>();
            assert_eq!(CONSTANT, black_box(size_of::<$t>()));
        })*
    };
}

fn sizes() {
    sizes!(
        Reorder, Reorder2, Tag8, Tag16, Tag32, Tag64, Mixed, NicheMulti, NicheBool, Nested, Str,
        Expr, Signed, Option<Signed>, Option<u8>, Option<u32>, Option<u64>,
        Option<bool>, Option<char>, Option<Option<bool>>, Option<String>, Option<Box<u8>>,
        Option<Tag32>, Option<Vec<u8>>, Option<(u32, bool)>, Result<u32, ()>, Result<u64, String>,
        Result<(), String>, Result<Box<u8>, String>, Option<std::num::NonZeroU32>, Option<&str>,
        Option<std::cmp::Ordering>, (u8, u32, u8), (u8, u64), [Option<u32>; 4],
        std::borrow::Cow<'static, str>, HashMap<u32, u32>, BTreeMap<u32, u32>, VecDeque<u8>,
        std::io::Error, Rc<str>, RefCell<Vec<u8>>, RefCell<u8>, Option<RefCell<u8>>,
        Never, Result<Infallible, String>, Result<u32, Infallible>, Option<Infallible>,
        ControlFlow<Result<Infallible, String>, u32>, Option<Result<Infallible, bool>>,
        Result<Infallible, Infallible>, Result<(Infallible, u32), u32>, Three, Wide,
    );
}

/// Each value through a call, a vector, a cell, a clone and an option of
/// options, compared with the first after each.
fn moved<T: Clone + Debug + PartialEq>(values: Vec<T>) {
    for (i, value) in values.iter().enumerate() {
        let passed = black_box(value.clone());
        assert_eq!(&passed, value);
        let cell = RefCell::new(None);
        *cell.borrow_mut() = Some(passed);
        let held = cell.into_inner();
        assert_eq!(held.as_ref(), Some(value));
        let twice: Option<Option<T>> = black_box(Some(held));
        let Some(Some(back)) = &twice else { panic!("{i} lost") };
        assert_eq!(back, value);
        assert_eq!(black_box(None::<Option<T>>), None);
        assert_eq!(black_box(Some(None::<T>)), Some(None));
        let result: Result<T, String> = black_box(Ok(value.clone()));
        assert_eq!(result.as_ref(), Ok(value));
        let error: Result<T, String> = black_box(Err(format!("{value:?}")));
        assert_eq!(error.unwrap_err(), format!("{value:?}"));
        for (j, other) in values.iter().enumerate() {
            assert_eq!(i == j, value == other, "{value:?} {other:?}");
        }
    }
    let mut boxes: Vec<Option<T>> = values.iter().cloned().map(Some).collect();
    boxes.swap(0, values.len() - 1);
    let first = boxes[0].take();
    println!("{first:?} {boxes:?}");
}

fn changed() {
    let mut multi = black_box(NicheMulti::A(Box::new(1), 2));
    if let NicheMulti::A(pointer, beside) = &mut multi {
        **pointer += 10;
        *beside += 20;
    }
    println!("{multi:?}");
    multi = NicheMulti::B(7);
    if let NicheMulti::B(beside) = &mut multi {
        *beside *= 3;
    }
    println!("{multi:?}");
    multi = NicheMulti::C;
    println!("{multi:?} {}", discriminant(&multi) == discriminant(&NicheMulti::C));
    let mut text = black_box(Str::A(String::from("a")));
    if let Str::A(string) = &mut text {
        string.push_str("bc");
    }
    let old = std::mem::replace(&mut text, Str::D(9));
    if let Str::D(number) = &mut text {
        *number += 1;
    }
    println!("{old:?} {text:?}");
    let mut row = [Some(1u32), None, Some(3), None];
    for slot in &mut row {
        *slot = match *slot {
            Some(x) if x > 1 => None,
            Some(x) => Some(x * 5),
            None => Some(8),
        };
    }
    println!("{row:?}");
    println!("{} {}", last_of(&Reorder(1, 2, 3)), is_unset(&black_box(None)));
    println!("{} {}", beside_of(&Str::D(5)), beside_of(&Str::A(String::from("a"))));
    println!("{} {} {}", Signed::Low as i32, Signed::High as i64, black_box(Signed::Zero) as u8);
    let Never::Some(only) = black_box(Never::Some(4));
    println!("{only}");
}

/// Destroyed as the variant that has values, wherever it was moved from.
enum Kept {
    Not(Infallible, Noisy),
    Both(Noisy, Noisy),
}

#[unsafe(no_mangle)]
#[inline(never)]
fn failed(x: Result<Infallible, String>) -> Result<u64, String> {
    x?;
    Ok(1)
}
#[unsafe(no_mangle)]
#[inline(never)]
fn is_failure(x: &Result<Infallible, String>) -> bool {
    x.is_err()
}
fn halves(x: u32) -> Result<u32, Noisy> {
    if x % 2 == 0 { Ok(x / 2) } else { Err(Noisy("odd", u64::from(x))) }
}
fn eighth(x: u32) -> Result<u32, Noisy> {
    let half = halves(x)?;
    let quarter = halves(half)?;
    Ok(halves(quarter)? + 100)
}
fn exits(x: u32) -> ControlFlow<Result<Infallible, Noisy>, u32> {
    match halves(x) {
        Ok(half) => ControlFlow::Continue(half),
        Err(noisy) => ControlFlow::Break(Err(noisy)),
    }
}

/// Values of enums some of whose variants have none.
fn absent() {
    moved(vec![Never::Some(1), Never::Some(0)]);
    moved(vec![Three::Some(1), Three::None, Three::Some(0)]);
    moved(vec![Wide::Some(1), Wide::Some(0)]);
    moved(vec![Ok::<u32, Infallible>(5), Ok(6)]);
    println!("{:?} {}", failed(Err("why".into())), is_failure(&Err(String::new())));
    for x in [8, 12, 6, 7] {
        match eighth(x) {
            Ok(value) => println!("{value}"),
            Err(noisy) => println!("not {}", noisy.speak()),
        }
        if let ControlFlow::Break(Err(noisy)) = black_box(exits(x)) {
            println!("broke {}", noisy.speak());
        }
    }
    let kept = black_box(Kept::Both(Noisy("first", 1), Noisy("second", 2)));
    let one = black_box(true);
    if one {
        if let Kept::Both(first, _) = kept {
            println!("took {}", first.speak());
        }
    }
    let rows: Vec<Result<Infallible, Noisy>> = vec![Err(Noisy("row", 1)), Err(Noisy("row", 2))];
    println!("{}", rows.iter().filter(|row| row.is_err()).count());
    drop(rows);
    let same = discriminant(&Never::Some(1)) == discriminant(&black_box(Never::Some(2)));
    println!("{same} {:?} {:?}", black_box(&ONLY), black_box(&FAILURES));
    assert!(matches!(black_box(None::<Infallible>), None));
}

const ONLY: Never = Never::Some(9);
const HELD: u32 = match ONLY {
    Never::Some(x) => x + size_of::<Never>() as u32,
    Never::Not(never) => match never {},
};
static FAILURES: [Option<Result<Infallible, u32>>; 3] = [Some(Err(HELD)), None, Some(Err(0))];

/// Reads the fixture's shape pins: a field after a reordered larger one, a
/// second variant's field beside the first one's niche, a tag in a niche.
#[unsafe(no_mangle)]
#[inline(never)]
fn last_of(x: &Reorder) -> u8 {
    x.2
}
#[unsafe(no_mangle)]
#[inline(never)]
fn beside_of(x: &Str) -> u32 {
    match x {
        Str::D(beside) => *beside,
        _ => 0,
    }
}
#[unsafe(no_mangle)]
#[inline(never)]
fn is_unset(x: &Option<bool>) -> bool {
    x.is_none()
}

/// The tail of an unsized struct is after its reordered prefix, wherever
/// its own alignment puts it.
struct Tail<T: ?Sized> {
    a: u8,
    b: u32,
    c: u8,
    tail: T,
}

struct Noisy(&'static str, u64);
impl Drop for Noisy {
    fn drop(&mut self) {
        println!("drop {} {}", self.0, self.1);
    }
}
trait Speak {
    fn speak(&self) -> String;
}
impl Speak for Noisy {
    fn speak(&self) -> String {
        format!("{}:{}", self.0, self.1)
    }
}
impl Speak for u16 {
    fn speak(&self) -> String {
        format!("u16 {self}")
    }
}

fn tails() {
    let slice: Box<Tail<[u16]>> = Box::new(Tail { a: 1, b: 2, c: 3, tail: [4u16, 5, 6] });
    println!("{} {} {} {:?} {}", slice.a, slice.b, slice.c, &slice.tail, size_of_val(&*slice) % 4);
    let speaker: Box<Tail<dyn Speak>> = Box::new(Tail { a: 7, b: 8, c: 9, tail: Noisy("tail", 10) });
    println!("{} {} {} {}", speaker.a, speaker.b, speaker.c, speaker.tail.speak());
    drop(speaker);
    let small: Rc<Tail<dyn Speak>> = Rc::new(Tail { a: 1, b: 2, c: 3, tail: 44u16 });
    let again = Rc::clone(&small);
    println!("{} {} {}", again.tail.speak(), again.b, Rc::strong_count(&small));
    let shared: Rc<RefCell<dyn Speak>> = Rc::new(RefCell::new(Noisy("cell", 11)));
    println!("{}", shared.borrow().speak());
    let nested: Box<Tail<Tail<[u8]>>> =
        Box::new(Tail { a: 1, b: 2, c: 3, tail: Tail { a: 4, b: 5, c: 6, tail: [7, 8] } });
    println!("{} {} {:?}", nested.c, nested.tail.b, &nested.tail.tail);
}

const LITERAL: Str = Str::D(77);
const PAIR: (u8, u32, u8) = (1, 0x0203_0405, 6);
const FOUND: u32 = match LITERAL {
    Str::D(number) => number,
    _ => 0,
};
static ROW: [NicheBool; 4] = [NicheBool::A(true), NicheBool::B, NicheBool::C, NicheBool::A(false)];
static NAMES: [Option<&str>; 3] = [Some("one"), None, Some("")];
static SHAPES: [Nested; 4] =
    [Nested::A(Tag32::B(1, 2)), Nested::B, Nested::C, Nested::A(Tag32::C)];
static EMPTY: Str = Str::A(String::new());
const BITS: [u64; 1] = unsafe { transmute::<(u32, u32), [u64; 1]>((1, 2)) };
const CHARS: [Option<char>; 3] = [Some('\u{10ffff}'), None, Some('\0')];
const OFFSETS: [usize; 3] = [offset_of!(Reorder2, 0), offset_of!(Reorder2, 1), offset_of!(Reorder2, 3)];

/// What a constant's evaluation writes is what the program reads.
fn constants() {
    println!("{:?} {FOUND} {:?}", black_box(LITERAL), black_box(PAIR));
    println!("{:?} {:?} {:?} {:?}", black_box(&ROW), black_box(&NAMES), black_box(&SHAPES), &EMPTY);
    println!("{:?}", black_box(CHARS));
    assert_eq!(BITS, unsafe { transmute::<(u32, u32), [u64; 1]>(black_box((1, 2))) });
    let value = black_box(Reorder2(1, 2, 3, 4));
    let base = &raw const value as usize;
    let at = [&raw const value.0 as usize, &raw const value.1 as usize, &raw const value.3 as usize];
    assert_eq!(OFFSETS, at.map(|address| address - base));
    let some = black_box(Some(Cell::new(Tag16::A(3))));
    some.as_ref().unwrap().set(Tag16::B);
    println!("{:?}", some.map(Cell::into_inner));
}

fn main() {
    sizes();
    moved(vec![Reorder(1, 2, 3), Reorder(3, 2, 1)]);
    moved(vec![Reorder2(1, 2, 3, 4), Reorder2(4, 3, 2, 1)]);
    moved(vec![Tag8::A(1), Tag8::B(1), Tag8::A(255)]);
    moved(vec![Tag16::A(0), Tag16::B, Tag16::A(65535)]);
    moved(vec![Tag32::A(1), Tag32::B(1, 0), Tag32::C]);
    moved(vec![Tag64::A(0), Tag64::B, Tag64::A(u64::MAX)]);
    moved(vec![Mixed::A(1, 2), Mixed::B(3), Mixed::C(4, 5, 6)]);
    moved(vec![NicheMulti::A(Box::new(1), 2), NicheMulti::B(2), NicheMulti::C]);
    moved(vec![NicheBool::A(false), NicheBool::B, NicheBool::C, NicheBool::A(true)]);
    moved(vec![Nested::A(Tag32::A(1)), Nested::B, Nested::C, Nested::A(Tag32::C)]);
    moved(vec![Str::A(String::from("x")), Str::B, Str::C, Str::D(1)]);
    moved(vec![
        Expr::Lit(1),
        Expr::Bin(Box::new(Expr::Unit), Box::new(Expr::Lit(2)), 3),
        Expr::Name(String::from("n")),
        Expr::List(vec![Expr::Unit, Expr::Lit(5)]),
        Expr::Unit,
    ]);
    moved(vec![Signed::Low, Signed::Zero, Signed::High]);
    moved(vec![(1u8, 2u32, 3u8), (3, 2, 1)]);
    moved(vec![Some('\0'), None, Some('\u{10ffff}')]);
    moved(vec![Some(true), Some(false), None]);
    changed();
    absent();
    tails();
    constants();
}
