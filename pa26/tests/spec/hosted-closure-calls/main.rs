//! Closures and constructors called through the call traits in a whole
//! graph: an adapter passes on the objects it is given and the caller's
//! result object, and a constructor builds its value in the caller's
//! object. A `Copy` object read for the last time is passed as it is.
use std::hint::black_box;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Big {
    a: u64,
    b: u64,
    c: u64,
    d: u64,
}

#[derive(Debug)]
pub struct Two(Big, Big);

#[derive(Debug)]
pub enum Kind {
    One(Big),
    Pair(u32, Big, Big),
    Named(String, ()),
    Empty,
}

#[derive(Debug)]
pub struct Noisy(&'static str, [u64; 4]);

impl Drop for Noisy {
    fn drop(&mut self) {
        println!("drop {} {:?}", self.0, self.1);
    }
}

fn big(a: u64) -> Big {
    Big { a, b: a + 1, c: a + 2, d: a + 3 }
}

#[inline(never)]
fn once<A, B>(f: impl FnOnce(A, u64) -> B, a: A) -> B {
    f(a, black_box(3))
}

#[inline(never)]
fn twice<A: Clone, B>(mut f: impl FnMut(A, u64) -> B, a: A) -> (B, B) {
    (f(a.clone(), 1), f(a, 2))
}

// A shared closure called once: the argument and the result pass through.
#[unsafe(no_mangle)]
pub fn d_once(n: &Big, a: Big) -> Two {
    let f = |mut b: Big, k: u64| {
        b.a += k + n.b;
        Two(b, *n)
    };
    once(f, a)
}

// A shared closure called through a mutable borrow.
#[unsafe(no_mangle)]
pub fn d_twice(n: &Big, a: Big) -> (Two, Two) {
    twice(|b: Big, k: u64| Two(Big { a: b.a * k, ..b }, *n), a)
}

// Constructors as function values.
#[unsafe(no_mangle)]
pub fn d_made(a: Big, b: Big) -> (Option<Kind>, Kind) {
    let one: fn(Big) -> Kind = black_box(Kind::One);
    let pair: fn(u32, Big, Big) -> Kind = black_box(Kind::Pair);
    (Some(a).map(one), pair(9, b, a))
}

#[unsafe(no_mangle)]
pub fn d_wrapped(a: &[Big]) -> Vec<Option<Big>> {
    a.iter().copied().map(Some).collect()
}

/// The callee's writes to its argument reach neither the caller's value
/// nor another argument.
fn overwritten(a: Big) -> (Big, Big, Big) {
    let mut seen = big(0);
    let mut f = |mut x: Big, mut y: Big| {
        x.a = 100;
        y.b = 200;
        seen = Big { a: x.b, b: y.a, ..x };
        y
    };
    let r = apply(&mut f, a, a);
    (a, r, seen)
}

#[derive(Clone, Copy, Debug)]
pub enum Either {
    Left(Big),
    Right(u64),
}

impl Either {
    #[inline(never)]
    fn bump(mut self, by: u64) -> Either {
        match &mut self {
            Either::Left(b) => b.a += by,
            Either::Right(n) => *n += by,
        }
        self
    }
}

#[inline(never)]
fn wipe(mut b: Big, n: u64) -> u64 {
    let was = b.a + n;
    b = black_box(big(900));
    was + b.b
}

// The receiver is a temporary: it is passed as it is.
#[unsafe(no_mangle)]
pub fn d_receiver(b: Big) -> Either {
    Either::Left(b).bump(3)
}

// The parameter is read once: the callee has it.
#[unsafe(no_mangle)]
pub fn d_last(b: Big) -> u64 {
    wipe(b, 1)
}

// The first read is not the last.
#[unsafe(no_mangle)]
pub fn d_again(b: Big) -> u64 {
    wipe(b, 1) + wipe(b, 2)
}

/// Reads that look like the last and are not: a store follows before the
/// call, a loop reads the place again, a borrow sees the callee's writes.
#[allow(unused_assignments)]
fn not_last(mut a: Big, b: Big, mut c: Big) -> [u64; 4] {
    let kept = &mut c;
    let first = wipe(a, {
        a = big(70);
        7
    });
    let mut sum = 0;
    for _ in 0..3 {
        sum += wipe(b, sum);
    }
    let third = wipe(*kept, 5);
    kept.a += 1;
    let mut turns = 0;
    let last = loop {
        let d = big(turns);
        let n = wipe(d, turns);
        turns += 1;
        if turns == 3 {
            break n;
        }
    };
    [first, sum, third + kept.a, last]
}

#[inline(never)]
fn apply<R>(f: &mut impl FnMut(Big, Big) -> R, a: Big, b: Big) -> R {
    f(a, b)
}

/// Destinations the call reads: the result is stored after the call.
fn onto(mut a: Big) -> Big {
    let k = 2;
    for _ in 0..3 {
        a = once(|b: Big, n| Big { a: b.d, b: b.a + n, c: b.b * k, d: b.c }, a);
    }
    a
}

/// An owned environment is destroyed after the call, its arguments by the
/// closure's body.
fn environments() {
    let held = Noisy("held", [1, 2, 3, 4]);
    let n = once(
        |a: Noisy, k| {
            println!("in {} {}", a.0, held.0);
            a.1[1] + held.1[2] + k
        },
        Noisy("argument", [5; 4]),
    );
    println!("{n}");
    let held = Noisy("moved", [6; 4]);
    let r = once(
        move |a: Noisy, _| {
            let _ = &held;
            a
        },
        Noisy("returned", [7; 4]),
    );
    println!("back {}", r.0);
}

fn objects(a: Big) {
    let calls: Vec<Box<dyn Fn(Big, u64) -> Two>> = vec![
        Box::new(|x, k| Two(x, big(k))),
        Box::new(move |x, k| Two(Big { a: k, ..a }, x)),
    ];
    for f in &calls {
        println!("{:?} {:?}", f(big(20), 5), once(f, big(30)));
    }
    for f in calls {
        println!("{:?}", once(f, a));
    }
    let boxed: Box<dyn FnOnce(Noisy, u64) -> Kind> =
        Box::new(move |n: Noisy, k| Kind::Pair(n.1[0] as u32, a, big(k)));
    println!("{:?}", once(boxed, Noisy("boxed", [8; 4])));
}

fn main() {
    let a = black_box(big(5));
    println!("{:?}", d_once(&a, big(10)));
    println!("{:?}", d_twice(&a, big(10)));
    println!("{:?}", d_made(a, big(40)));
    println!("{:?}", d_wrapped(&[a, big(50), big(60)]));
    println!("{:?}", overwritten(a));
    println!("{:?}", onto(a));
    println!("{:?} {} {}", d_receiver(a), d_last(a), d_again(a));
    println!("{:?} {:?}", not_last(a, a, a), Either::Right(4).bump(5));
    environments();
    objects(a);
    let named = ["x", "y"].map(|s| (s.to_string(), ())).map(|(s, u)| Kind::Named(s, u));
    println!("{named:?} {:?}", Kind::Empty);
}
