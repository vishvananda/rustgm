//! Objects made where they are wanted: bindings and results evaluated in
//! place, reads and aggregates made at their use, and the cases that must
//! keep a slot of their own because the destination is read first. An
//! argument passed by address is the callee's, which changes it in place.

use std::hint::black_box;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Big {
    a: u64,
    b: u64,
    c: u64,
    d: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Two {
    x: Big,
    y: Big,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tree {
    Leaf(Big),
    Node(Big, Box<Tree>),
    Named { name: String, at: Two },
}

const fn big(n: u64) -> Big {
    Big { a: n, b: n + 1, c: n + 2, d: n + 3 }
}

/// A result built in the caller's object.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_make(n: u64) -> Big {
    Big { a: n, b: n * 2, c: n * 3, d: n * 4 }
}

/// A call's result that is this one's.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_pass(n: u64) -> Big {
    d_make(n + 1)
}

/// One copy from place to place.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_copy(to: &mut Big, from: &Big) {
    *to = *from;
}

/// Fields copied and built in the result.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_nest(p: &Big, n: u64) -> Two {
    Two { x: *p, y: Big { a: n, ..*p } }
}

/// The binding every return reads is the caller's object.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_named(p: &Two, c: bool) -> Two {
    let mut out = *p;
    out.x.a += 1;
    if c {
        out.y = out.x;
        return out;
    }
    out.y.d = 9;
    out
}

/// Each destination is read by what replaces it.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_swap(t: &mut Two) {
    *t = Two { x: t.y, y: t.x };
}

#[inline(never)]
fn rotate(v: &mut [Big; 3]) {
    *v = [v[1], v[2], v[0]];
}

#[inline(never)]
fn renew(b: &mut Big) {
    *b = d_make(b.d);
}

#[inline(never)]
fn next(b: &Big) -> Big {
    Big { a: b.d, b: b.c, c: b.b, d: b.a }
}

/// A binding made from itself, and one of the same name made from the
/// one it hides.
#[inline(never)]
fn turns(n: u64) -> Big {
    let mut b = big(n);
    for _ in 0..3 {
        b = next(&b);
        let b2 = next(&b);
        let b2 = Big { a: b2.b, ..next(&b2) };
        b = Big { d: b2.a, ..b };
    }
    b
}

/// Writes its target when destroyed.
struct Late(*mut Big);

impl Drop for Late {
    fn drop(&mut self) {
        unsafe { (*self.0).a = 1000 }
    }
}

/// The result is read before the destructor writes the binding.
#[inline(never)]
fn before_drop(n: u64) -> Big {
    let mut b = big(n);
    let _late = Late(&raw mut b);
    b
}

/// So is a result built from it.
#[inline(never)]
fn built_before_drop(n: u64) -> Two {
    let mut b = big(n);
    let _late = Late(&raw mut b);
    Two { x: b, y: b }
}

/// Later statements write what an aggregate has read.
#[inline(never)]
fn read_then_written(t: &mut Two) -> (Big, u64, Big) {
    (t.x, { t.x.a = 50; t.x.a }, t.x)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Shifted {
    pad: u64,
    at: Big,
}

#[repr(C)]
#[derive(Clone, Copy)]
union Over {
    low: Big,
    high: Shifted,
}

/// Fields that overlap in part.
#[inline(never)]
fn slide(u: &mut Over) -> [Big; 2] {
    unsafe {
        u.low = u.high.at;
        let first = u.low;
        u.high.at = u.low;
        [first, u.high.at]
    }
}

#[inline(never)]
fn choose(n: u64, p: &Big) -> Option<Two> {
    match n {
        0 => None,
        1 => Some(Two { x: *p, y: d_make(n) }),
        2 => {
            let t = Two { x: d_make(n), y: *p };
            Some(t)
        }
        _ => return Some(d_nest(p, n)),
    }
}

/// Every arm makes the result where it is wanted.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_arms(n: u64, p: &Big) -> Two {
    let first = match n {
        0 => *p,
        1 => d_make(4),
        2 if p.a > 2 => Big { a: p.b, ..*p },
        _ => {
            if n > 5 { d_make(n) } else { Big { a: n, b: n, c: n, d: n } }
        }
    };
    Two { x: first, y: first }
}

/// The arms read what the result replaces.
#[inline(never)]
fn rearranged(n: u64, p: &Big) -> Big {
    let mut b = *p;
    for i in 0..n {
        b = match i % 3 {
            0 => Big { a: b.b, b: b.a, c: b.d, d: b.c },
            1 => {
                let c = b;
                if c.a > 6 { Big { a: c.d, ..b } } else { d_make(b.a) }
            }
            _ => b,
        };
    }
    b
}

/// A binding made again from the call it is moved into.
#[inline(never)]
fn renewed(n: u64) -> Owned {
    let mut o = owned(n);
    for i in 0..n {
        o = marked(o, i);
        o = if i % 2 == 0 { marked(o, 100) } else { Owned { tag: o.tag + 1, ..o } };
    }
    o
}

#[inline(never)]
fn marked(o: Owned, by: u64) -> Owned {
    let list = vec![by as u32, o.list.len() as u32];
    let name = format!("{}{by}", o.name);
    Owned { name, list, tag: o.tag * 2 }
}

/// A loop's result, and one that an early return passes by.
#[inline(never)]
fn found(v: &[Big], at: u64) -> Result<Big, Two> {
    let mut i = 0;
    let hit = loop {
        let Some(b) = v.get(i) else {
            return Err(Two { x: v[0], y: big(at) });
        };
        if b.a == at {
            break *b;
        }
        i += 1;
    };
    Ok(hit)
}

/// Small objects cross calls as scalars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Small {
    a: u32,
    b: u32,
    c: u32,
}

#[inline(never)]
fn small(s: Small, t: &mut Small) -> Small {
    let old = *t;
    *t = Small { a: s.c, b: s.b, c: s.a };
    if old.a > 3 { old } else { *t }
}

/// Built, moved and destroyed once each.
#[inline(never)]
fn grow(t: Tree, n: u64) -> Tree {
    match t {
        Tree::Leaf(b) => Tree::Node(b, Box::new(Tree::Leaf(big(n)))),
        Tree::Node(b, rest) => {
            let rest = grow(*rest, n);
            Tree::Node(next(&b), Box::new(rest))
        }
        Tree::Named { name, at } => {
            let name = name + "!";
            Tree::Named { at: Two { x: at.y, y: at.x }, name }
        }
    }
}

#[inline(never)]
fn replace(t: &mut Tree, n: u64) {
    *t = Tree::Named { name: format!("n{n}"), at: Two { x: big(n), y: big(n + 10) } };
}

#[inline(never)]
fn fallible(n: u64) -> Result<Two, String> {
    let x = if n > 2 { Err(format!("bad {n}")) } else { Ok(big(n)) }?;
    let mut two = Two { x, y: x };
    two.y.b = 77;
    Ok(two)
}

/// An argument taken by value, changed and returned.
#[inline(never)]
fn through(mut t: Two, other: Two) -> Two {
    t.x = other.y;
    t.y.a = other.x.a;
    t
}

/// More than fits a register pair, and moved when it is passed.
#[derive(Clone, Debug, PartialEq)]
pub struct Owned {
    name: String,
    list: Vec<u32>,
    tag: u64,
}

fn owned(n: u64) -> Owned {
    Owned { name: format!("o{n}"), list: vec![n as u32; 2], tag: n }
}

/// The parameter is the binding.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_take(mut o: Owned) -> usize {
    o.tag += 1;
    o.list.push(o.tag as u32);
    o.name.len() + o.list.len()
}

/// What is moved is passed where it is.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_hand_on(o: Owned) -> usize {
    d_take(o)
}

/// A `Copy` value is copied for the callee.
#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_keep(b: Big) -> u64 {
    d_spend(b) + b.a
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn d_spend(mut b: Big) -> u64 {
    b.a *= 100;
    let p = &mut b;
    p.b += p.a;
    p.b
}

/// The parameter comes back in the caller's object.
#[inline(never)]
fn renamed(mut o: Owned, by: &str) -> Owned {
    o.name.push_str(by);
    o
}

struct Pair {
    left: Owned,
    right: Owned,
}

/// Fields move out one by one and are made again, between calls that
/// change what they are given.
#[inline(never)]
fn fields(mut p: Pair) -> (usize, Pair) {
    let mut n = d_take(p.left);
    p.left = renamed(p.right, "+");
    p.right = owned(n as u64);
    n += d_take(p.right.clone());
    p.left = renamed(p.left, "-");
    (n, Pair { left: p.right, right: p.left })
}

/// The first argument moves before the second makes the binding again.
#[inline(never)]
fn ordered(mut o: Owned) -> (usize, Owned) {
    let n = both(o, {
        o = owned(70);
        o.tag
    });
    (n, o)
}

#[inline(never)]
fn both(mut o: Owned, n: u64) -> usize {
    o.list.clear();
    o.name.clear();
    o.tag as usize * 1000 + n as usize
}

/// Moved out of a box, a vector and an option, then their owners go.
#[inline(never)]
fn unboxed(b: Box<Owned>, mut v: Vec<Owned>, o: Option<Owned>) -> usize {
    let last = v.pop().unwrap();
    d_take(*b) + d_take(last) + o.map_or(0, d_take) + v.len()
}

trait Eats {
    fn eat(&self, o: Owned, b: Big) -> usize;
}

struct Plain(usize);

impl Eats for Plain {
    fn eat(&self, mut o: Owned, mut b: Big) -> usize {
        o.tag += self.0 as u64;
        b.d += o.tag;
        d_take(o) + b.d as usize
    }
}

/// Through objects, pointers and closures, that own what they are given.
#[inline(never)]
fn indirect(e: &dyn Eats, f: fn(Owned) -> usize, g: Box<dyn FnOnce(Owned, Big) -> Owned>, b: Big) -> Owned {
    let n = e.eat(owned(3), b) + f(owned(4));
    let mut o = g(owned(n as u64), b);
    o.tag += b.d;
    o
}

fn main() {
    let b = black_box(big(5));
    println!("{:?} {:?}", d_make(2), d_pass(2));
    let mut to = big(0);
    d_copy(&mut to, &b);
    println!("{to:?}");
    let mut two = d_nest(&b, 40);
    println!("{two:?}");
    println!("{:?}\n{:?}", d_named(&two, true), d_named(&two, false));
    d_swap(&mut two);
    println!("{two:?}");
    let mut three = [big(1), big(10), big(20)];
    rotate(&mut three);
    println!("{three:?}");
    renew(&mut to);
    println!("{to:?} {:?}", turns(3));
    println!("{:?} {:?}", before_drop(6), built_before_drop(7));
    println!("{:?}", read_then_written(&mut two));
    let mut over = Over { high: Shifted { pad: 1, at: big(30) } };
    println!("{:?}", slide(&mut over));
    for n in 0..4 {
        println!("{:?} {:?}", choose(n, &b), fallible(n));
    }
    let mut tree = Tree::Leaf(b);
    for n in 0..3 {
        tree = grow(tree, n);
    }
    println!("{tree:?}");
    replace(&mut tree, 4);
    println!("{:?}", grow(tree.clone(), 0));
    two = through(two, two);
    println!("{two:?} {:?}", through(two, Two { x: to, y: b }));
    let o = owned(1);
    println!("{} {} {o:?}", d_take(o.clone()), d_hand_on(o.clone()));
    println!("{} {}", d_keep(b), d_spend(b));
    let (n, pair) = fields(Pair { left: o, right: owned(2) });
    println!("{n} {:?} {:?}", pair.left, pair.right);
    println!("{:?}", ordered(owned(8)));
    println!("{}", unboxed(Box::new(owned(5)), vec![owned(6), owned(7)], Some(owned(9))));
    let mut held = owned(11);
    let g = Box::new(move |mut o: Owned, mut b: Big| {
        held.tag += 1;
        b.a += held.tag;
        o.list.push(b.a as u32);
        o.name += &held.name;
        o
    });
    println!("{:?} {b:?}", indirect(&Plain(2), d_take, g, b));
    for n in [0, 1, 2, 3, 6] {
        println!("{:?} {:?}", d_arms(n, &b), rearranged(n, &b));
    }
    println!("{:?}", renewed(5));
    println!("{:?} {:?}", found(&[big(1), big(2)], 2), found(&[big(1), big(2)], 3));
    let mut t = Small { a: 1, b: 2, c: 3 };
    for a in 2..5 {
        println!("{:?} {t:?}", small(Small { a, b: a + 5, c: 4 }, &mut t));
    }
}
