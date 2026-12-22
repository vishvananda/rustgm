// Small aggregates across Rust calls: 1, 2, 4, 8 and 16 bytes pass as one
// scalar, whatever the callee is reached through. Each value is checked on
// the far side of a call that is not inlined.
use std::fmt::Debug;
use std::hint::black_box;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Index(u32);
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Real(f64);
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Flag(bool);
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pair(u8, u8);
/// Eight bytes with three of padding.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Padded(u8, u32);
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sixteen(u64, u32);
/// Sizes no scalar has.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Three([u8; 3]);
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Twelve(u32, u32, u32);
/// Twenty-four bytes stay in memory.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Large(u64, u64, u64);
#[derive(Clone, Copy)]
pub union Bits {
    int: u32,
    float: f32,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tagged {
    None,
    Small(u16),
    Word(u32),
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_index(x: Index) -> Index {
    Index(x.0 + 1)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_real(x: Real) -> Real {
    Real(x.0 * 2.0)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_flag(x: Flag) -> Flag {
    Flag(!x.0)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_pair(x: Pair) -> Pair {
    Pair(x.1, x.0)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_padded(x: Padded) -> Padded {
    Padded(x.0 ^ 0xff, x.1.swap_bytes())
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_sixteen(x: Sixteen) -> Sixteen {
    Sixteen(x.0.rotate_left(8), x.1 + 1)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_twelve(x: Twelve) -> Twelve {
    Twelve(x.2, x.0, x.1)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_three(x: Three) -> Three {
    Three([x.0[2], x.0[0], x.0[1]])
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_large(x: Large) -> Large {
    Large(x.2, x.0, x.1)
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_bits(x: Bits) -> Bits {
    Bits { int: unsafe { x.int } | 0x8000_0000 }
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_tagged(x: Tagged) -> Tagged {
    match x {
        Tagged::None => Tagged::Small(7),
        Tagged::Small(n) => Tagged::Word(u32::from(n) + 1),
        Tagged::Word(_) => Tagged::None,
    }
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_slice(x: &[u8]) -> &[u8] {
    &x[1..]
}
#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_option(x: Option<u32>) -> Option<u32> {
    x.map(|n| n ^ 1)
}
/// The C convention keeps the platform's classes.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mixed {
    a: f32,
    b: f32,
    c: u32,
}
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn pass_c(x: Mixed) -> Mixed {
    Mixed { a: x.b, b: x.a, c: x.c + 1 }
}

trait Shape {
    fn area(&self, scale: Index) -> Option<u32>;
    fn grow(&mut self, by: Pair) -> Sixteen;
    fn finish(self: Box<Self>) -> Tagged;
}
struct Square(u32);
impl Shape for Square {
    fn area(&self, scale: Index) -> Option<u32> {
        self.0.checked_mul(self.0)?.checked_mul(scale.0)
    }
    fn grow(&mut self, by: Pair) -> Sixteen {
        self.0 += u32::from(by.0) * u32::from(by.1);
        Sixteen(u64::from(self.0), u32::from(by.0))
    }
    fn finish(self: Box<Self>) -> Tagged {
        Tagged::Word(self.0)
    }
}

/// Callable objects reached through one, two and three references, whose
/// receiver is an object reference passed by its address.
#[inline(never)]
fn call_ref(f: &dyn Fn(Index, &str) -> Option<u32>, s: &str) -> Option<u32> {
    f(Index(2), s)
}
#[inline(never)]
fn call_twice(f: &&dyn Fn(Index, &str) -> Option<u32>, s: &str) -> Option<u32> {
    f(Index(3), s)
}
#[inline(never)]
fn call_thrice(f: &&&dyn Fn(Index, &str) -> Option<u32>, s: &str) -> Option<u32> {
    f(Index(4), s)
}
#[inline(never)]
fn call_mut(f: &mut dyn FnMut(Pair) -> Sixteen) -> Sixteen {
    f(Pair(1, 2));
    f(Pair(3, 4))
}
#[inline(never)]
fn call_generic<F: FnMut(Pair) -> Sixteen>(mut f: F) -> Sixteen {
    f(Pair(5, 6))
}
#[inline(never)]
fn call_once(f: Box<dyn FnOnce(Tagged) -> Real>) -> Real {
    f(Tagged::Small(9))
}

/// Values of odd sizes between neighbours that must keep their bytes: in
/// an array, a tuple spread over a callable's inputs, a cloned capture, a
/// vector written through a pointer.
fn neighbours() {
    let mut row = black_box([Three([1, 2, 3]), Three([4, 5, 6]), Three([7, 8, 9])]);
    row[1] = pass_three(row[1]);
    show("row", row);
    let mut wide = black_box([Twelve(1, 2, 3); 3]);
    wide[1] = pass_twelve(wide[1]);
    show("wide", wide);
    let mut list = Vec::with_capacity(3);
    for i in 0..3 {
        list.push(pass_twelve(Twelve(i, i + 1, i + 2)));
        list.insert(0, pass_twelve(list[i as usize]));
    }
    list.swap(0, 2);
    show("list", &list);
    let spread: Box<dyn Fn(Three, Twelve, u8) -> (Three, u8)> =
        Box::new(|a, b, c| (Three([a.0[0] + c, b.1 as u8, 3]), c + 1));
    show("spread", spread(Three([1, 1, 1]), Twelve(5, 6, 7), 8));
    let held = (black_box(Three([9, 8, 7])), black_box(Twelve(6, 5, 4)), String::from("kept"));
    let capture = move || format!("{:?} {:?} {}", held.0, held.1, held.2);
    let copy = capture.clone();
    drop(capture);
    show("capture", copy());
    let cell = std::cell::Cell::new((Three([0; 3]), 0xaau8));
    cell.set((pass_three(Three([1, 2, 3])), 0xbb));
    show("cell", cell.get());
}

fn show<T: Debug>(name: &str, value: T) {
    println!("{name}: {value:?}");
}

fn main() {
    show("index", pass_index(black_box(Index(41))));
    show("real", pass_real(black_box(Real(1.25))));
    show("flag", pass_flag(black_box(Flag(true))));
    show("pair", pass_pair(black_box(Pair(1, 2))));
    show("padded", pass_padded(black_box(Padded(0x0f, 0x0102_0304))));
    show("sixteen", pass_sixteen(black_box(Sixteen(0x0123_4567_89ab_cdef, 7))));
    show("twelve", pass_twelve(black_box(Twelve(1, 2, 3))));
    show("three", pass_three(black_box(Three([1, 2, 3]))));
    neighbours();
    show("large", pass_large(black_box(Large(1, 2, 3))));
    show("bits", unsafe { pass_bits(black_box(Bits { float: 1.5 })).float });
    for x in [Tagged::None, Tagged::Small(65535), Tagged::Word(3)] {
        show("tagged", pass_tagged(black_box(x)));
    }
    show("slice", pass_slice(black_box(b"xyz")));
    show("option", (pass_option(black_box(Some(6))), pass_option(black_box(None))));
    show("c", pass_c(black_box(Mixed { a: 1.0, b: 2.0, c: 3 })));

    // Function pointers of each convention.
    let through: [fn(Tagged) -> Tagged; 2] = black_box([pass_tagged, |_| Tagged::Small(1)]);
    show("pointers", (through[0](Tagged::None), through[1](Tagged::None)));
    let c: extern "C" fn(Mixed) -> Mixed = black_box(pass_c);
    show("c pointer", c(Mixed { a: 0.5, b: 0.25, c: 9 }));

    // Virtual calls with small arguments, results and owned receivers.
    let mut shape: Box<dyn Shape> = black_box(Box::new(Square(5)));
    show("area", (shape.area(Index(3)), shape.area(Index(u32::MAX))));
    show("grow", shape.grow(Pair(2, 3)));
    show("finish", shape.finish());

    let base = black_box(10u32);
    let f = move |i: Index, s: &str| s.len().checked_sub(1).map(|n| n as u32 + i.0 * base);
    show("ref", (call_ref(&f, "abc"), call_ref(&f, "")));
    show("twice", call_twice(&(&f as &dyn Fn(Index, &str) -> Option<u32>), "abcd"));
    show("thrice", call_thrice(&&(&f as &dyn Fn(Index, &str) -> Option<u32>), "abcde"));
    let mut total = 0u64;
    let mut g = |p: Pair| {
        total += u64::from(p.0) * 10 + u64::from(p.1);
        Sixteen(total, u32::from(p.1))
    };
    show("mut", call_mut(&mut g));
    // An object reference itself as the generic callable.
    show("generic", call_generic(&mut g as &mut dyn FnMut(Pair) -> Sixteen));
    show("total", total);
    show("once", call_once(Box::new(move |t| Real(if t == Tagged::Small(9) { 0.5 } else { 0.0 }))));
    show("array", [Index(3), Index(1), Index(2)].iter().copied().max_by_key(|i| i.0).map(pass_index));
}
