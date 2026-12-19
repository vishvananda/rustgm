#![no_std]
#![no_main]

use core::fmt::{self, Write};
use core::prelude::v1::test as unit_test;

#[unit_test]
fn only_in_a_test_build() {
    let _: u32 = "removed";
}

#[link(name = "c")]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn abort() -> !;
}

/// Buffered standard output through `core::fmt::Write` and libc `write`.
struct Out {
    buf: [u8; 256],
    len: usize,
}

impl Out {
    fn flush(&mut self) {
        let mut done = 0;
        while done < self.len {
            let n = unsafe { write(1, self.buf.as_ptr().add(done), self.len - done) };
            if n <= 0 {
                unsafe { abort() }
            }
            done += n as usize;
        }
        self.len = 0;
    }
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len == self.buf.len() {
                self.flush();
            }
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { abort() }
}

#[unsafe(no_mangle)]
pub extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    let mut out = Out { buf: [0; 256], len: 0 };
    let status = match run(&mut out) {
        Ok(()) => 0,
        Err(fmt::Error) => 1,
    };
    out.flush();
    status
}

use core::cell::Cell;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;
use core::ops::{Add, AddAssign, Index, IndexMut, Mul, Neg, Not, Sub};

trait Shape {
    fn area(&self) -> u32;
    fn name(&self) -> &'static str {
        "shape"
    }
    fn describe(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "{}:{}", self.name(), self.area())
    }
}

struct Square(u32);
struct Rect {
    w: u32,
    h: u32,
}

impl Shape for Square {
    fn area(&self) -> u32 {
        self.0 * self.0
    }
    fn name(&self) -> &'static str {
        "square"
    }
}

impl Shape for Rect {
    fn area(&self) -> u32 {
        self.w * self.h
    }
}

fn total_area(shapes: &[&dyn Shape]) -> u32 {
    shapes.iter().map(|shape| shape.area()).sum()
}

fn largest<'a, S: Shape + ?Sized>(a: &'a S, b: &'a S) -> &'a S {
    if a.area() >= b.area() { a } else { b }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
struct Vec2 {
    x: i32,
    y: i32,
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, other: Vec2) -> Vec2 {
        Vec2 { x: self.x + other.x, y: self.y + other.y }
    }
}

impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, other: Vec2) -> Vec2 {
        Vec2 { x: self.x - other.x, y: self.y - other.y }
    }
}

impl Mul<i32> for Vec2 {
    type Output = Vec2;
    fn mul(self, scale: i32) -> Vec2 {
        Vec2 { x: self.x * scale, y: self.y * scale }
    }
}

impl Mul<Vec2> for Vec2 {
    type Output = i32;
    fn mul(self, other: Vec2) -> i32 {
        self.x * other.x + self.y * other.y
    }
}

impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        Vec2 { x: -self.x, y: -self.y }
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, other: Vec2) {
        self.x += other.x;
        self.y += other.y;
    }
}

impl Index<usize> for Vec2 {
    type Output = i32;
    fn index(&self, index: usize) -> &i32 {
        match index {
            0 => &self.x,
            _ => &self.y,
        }
    }
}

impl IndexMut<usize> for Vec2 {
    fn index_mut(&mut self, index: usize) -> &mut i32 {
        match index {
            0 => &mut self.x,
            _ => &mut self.y,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flags(u8);

impl Not for Flags {
    type Output = Flags;
    fn not(self) -> Flags {
        Flags(!self.0)
    }
}

struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
}

fn hash_of<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut hasher = Fnv(0xcbf2_9ce4_8422_2325);
    value.hash(&mut hasher);
    hasher.finish()
}

trait Container {
    type Item;
    const CAPACITY: usize;
    fn get(&self, index: usize) -> Option<&Self::Item>;
    fn first(&self) -> Option<&Self::Item> {
        self.get(0)
    }
}

struct Stack<T, const N: usize> {
    items: [Option<T>; N],
    len: usize,
}

impl<T: Copy, const N: usize> Stack<T, N> {
    fn new() -> Self {
        Stack { items: [None; N], len: 0 }
    }
    fn push(&mut self, item: T) -> Result<(), T> {
        if self.len == N {
            return Err(item);
        }
        self.items[self.len] = Some(item);
        self.len += 1;
        Ok(())
    }
    fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        self.items[self.len].take()
    }
}

impl<T, const N: usize> Container for Stack<T, N> {
    type Item = T;
    const CAPACITY: usize = N;
    fn get(&self, index: usize) -> Option<&T> {
        self.items.get(index).and_then(|slot| slot.as_ref())
    }
}

fn sum_first<C: Container>(container: &C) -> usize
where
    C::Item: Copy + Into<u64>,
{
    container.first().map_or(0, |item| (*item).into() as usize) + C::CAPACITY
}

struct Meters<T>(f64, PhantomData<T>);
struct Metric;

impl<T> Meters<T> {
    fn double(&self) -> Meters<T> {
        Meters(self.0 * 2.0, PhantomData)
    }
}

struct Noisy<'a> {
    id: u8,
    log: &'a Cell<u32>,
}

impl Drop for Noisy<'_> {
    fn drop(&mut self) {
        self.log.set(self.log.get() * 10 + u32::from(self.id));
    }
}

fn apply<F: Fn(i32) -> i32>(f: F, value: i32) -> i32 {
    f(value)
}

fn apply_mut<F: FnMut(i32)>(mut f: F, times: i32) {
    for i in 0..times {
        f(i);
    }
}

fn apply_once<F: FnOnce() -> R, R>(f: F) -> R {
    f()
}

fn adder(amount: i32) -> impl Fn(i32) -> i32 {
    move |value| value + amount
}

fn compose<A, B, C>(f: impl Fn(A) -> B, g: impl Fn(B) -> C) -> impl Fn(A) -> C {
    move |value| g(f(value))
}

fn twice(f: fn(i32) -> i32, value: i32) -> i32 {
    f(f(value))
}

fn triple(value: i32) -> i32 {
    value * 3
}

fn evens(limit: u32) -> impl Iterator<Item = u32> + Clone {
    (0..limit).filter(|v| v % 2 == 0)
}

/// The largest key that `key` gives an entry of `list`, with the first entry
/// that has it. Only the borrowed callable's bound names `K`.
fn largest_by<'a, T, K: PartialOrd>(list: &'a [T], key: &impl Fn(&T) -> K) -> Option<(K, &'a T)> {
    let mut best: Option<(K, &'a T)> = None;
    for entry in list {
        let next = key(entry);
        if best.as_ref().is_none_or(|(most, _)| next > *most) {
            best = Some((next, entry));
        }
    }
    best
}

fn keys_of<T, K, F: Fn(&T) -> K>(pair: &[T; 2], key: &F) -> [K; 2] {
    [key(&pair[0]), key(&pair[1])]
}

fn weight(v: &Vec2) -> (i32, i32) {
    (v.x * v.x + v.y * v.y, v.x)
}

fn first<T: Copy>(pair: &(T, T)) -> T {
    pair.0
}

/// A slice view that forwards key checks to the slice's own methods.
struct Ledger<'s>(&'s [Vec2]);

impl Ledger<'_> {
    // `T` occurs only in the callable bound, whose input names the method's
    // own lifetime `'a`, as in `<[T]>::is_sorted_by_key`. The caller's bound,
    // matched at the call's lifetime, fixes `T` before `T: PartialOrd` is
    // proved.
    fn is_sorted_by_key<'a, F, T>(&'a self, key: F) -> bool
    where
        F: FnMut(&'a Vec2) -> T,
        T: PartialOrd,
    {
        self.0.is_sorted_by_key(key)
    }
}

fn stable_key<'a, F, T>(item: &'a Vec2, mut key: F) -> bool
where
    F: FnMut(&'a Vec2) -> T,
    T: Clone + PartialEq,
{
    let once = key(item);
    once.clone() == key(item)
}

fn forward_key<'a, F, T>(item: &'a Vec2, key: F) -> bool
where
    F: FnMut(&'a Vec2) -> T,
    T: Clone + PartialEq,
{
    stable_key(item, key)
}

/// itertools 0.14's tuple-combination contract. The pair impl's premise
/// names `I::Item`; the adapter's item and its `Clone` bound name `A`, the
/// premise's normal form under `I: Iterator<Item = A>`.
trait HasPairs<I>: Sized {
    type Pairs: From<I> + Iterator<Item = Self>;
}

struct Single<I> {
    iter: I,
}

impl<I> From<I> for Single<I> {
    fn from(iter: I) -> Self {
        Single { iter }
    }
}

impl<I: Iterator> Iterator for Single<I> {
    type Item = (I::Item,);
    fn next(&mut self) -> Option<Self::Item> {
        self.iter.next().map(|x| (x,))
    }
}

impl<I: Iterator> HasPairs<I> for (I::Item,) {
    type Pairs = Single<I>;
}

struct Pairs<I: Iterator> {
    first: Option<I::Item>,
    iter: I,
}

impl<I: Iterator + Clone> From<I> for Pairs<I> {
    fn from(mut iter: I) -> Self {
        Pairs { first: iter.next(), iter }
    }
}

impl<I: Iterator + Clone> From<I> for Pairs<core::iter::Fuse<I>> {
    fn from(iter: I) -> Self {
        Self::from(iter.fuse())
    }
}

impl<I, A> Iterator for Pairs<I>
where
    I: Iterator<Item = A> + Clone,
    A: Clone,
{
    type Item = (A, A);
    fn next(&mut self) -> Option<(A, A)> {
        let first = self.first.clone()?;
        let second = self.iter.next()?;
        Some((first, second))
    }
}

impl<I, A> HasPairs<I> for (A, A)
where
    I: Iterator<Item = A> + Clone,
    I::Item: Clone,
{
    type Pairs = Pairs<core::iter::Fuse<I>>;
}

fn pairs_of<T, I>(iter: I) -> T::Pairs
where
    I: Iterator + Clone,
    I::Item: Clone,
    T: HasPairs<I>,
{
    T::Pairs::from(iter)
}

/// rand_core 0.6's block generator. The member's declared bound names
/// `Self::Item`; the impl repeats it at the item's known result, so both
/// views of `results` are one premise.
trait BlockCore {
    type Item;
    type Results: AsRef<[Self::Item]> + AsMut<[Self::Item]> + Default;
    fn generate(&mut self, results: &mut Self::Results);
}

struct BlockRng<R: BlockCore> {
    results: R::Results,
    index: usize,
    core: R,
}

trait NextWord {
    fn next_word(&mut self) -> u32;
}

impl<R: BlockCore<Item = u32>> NextWord for BlockRng<R>
where
    <R as BlockCore>::Results: AsRef<[u32]> + AsMut<[u32]>,
{
    fn next_word(&mut self) -> u32 {
        if self.index >= self.results.as_ref().len() {
            self.core.generate(&mut self.results);
            self.index = 0;
        }
        let value = self.results.as_ref()[self.index];
        self.index += 1;
        value
    }
}

struct Steps(u32);

impl BlockCore for Steps {
    type Item = u32;
    type Results = [u32; 4];
    fn generate(&mut self, results: &mut [u32; 4]) {
        for slot in results.as_mut() {
            self.0 += 3;
            *slot = self.0;
        }
    }
}

/// im 15.1's `HashSet::retain` lookup. `A: Borrow<BK>` has one candidate,
/// the reflexive impl, so `BK = A` is settled before `&Keyed<A>` coerces
/// through `Deref` to `&BK`.
struct Keyed<A>(A);

impl<A> core::ops::Deref for Keyed<A> {
    type Target = A;
    fn deref(&self) -> &A {
        &self.0
    }
}

trait KeyOf {
    type Key: Eq;
    fn key_of(&self) -> &Self::Key;
}

impl<A: Eq> KeyOf for Keyed<A> {
    type Key = A;
    fn key_of(&self) -> &A {
        &self.0
    }
}

struct Slots<V> {
    items: [V; 3],
}

impl<V: KeyOf> Slots<V> {
    fn position<BK>(&self, key: &BK) -> Option<usize>
    where
        BK: Eq + ?Sized,
        V::Key: core::borrow::Borrow<BK>,
    {
        self.items
            .iter()
            .position(|item| core::borrow::Borrow::borrow(item.key_of()) == key)
    }
}

fn find_keyed<A: Eq>(slots: &Slots<Keyed<A>>, value: &Keyed<A>) -> Option<usize> {
    slots.position(value)
}

/// Counts capture groups and name bytes as regex-automata's
/// `GroupInfo::new` does. The pattern list's item fixes `G`, and only then
/// does `G`'s item fix `N` for `N: AsRef<str>`.
fn group_names<P, G, N>(pattern_groups: P) -> (usize, usize)
where
    P: IntoIterator<Item = G>,
    G: IntoIterator<Item = Option<N>>,
    N: AsRef<str>,
{
    let mut groups = 0;
    let mut bytes = 0;
    for pattern in pattern_groups {
        for group in pattern {
            groups += 1;
            if let Some(name) = group {
                bytes += name.as_ref().len();
            }
        }
    }
    (groups, bytes)
}

trait Animal {
    fn sound(&self) -> &'static str;
}
trait Named: Animal {
    fn title(&self) -> &'static str;
    fn speak(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "{} says {}", self.title(), self.sound())
    }
}
struct Dog;
impl Animal for Dog {
    fn sound(&self) -> &'static str {
        "woof"
    }
}
impl Named for Dog {
    fn title(&self) -> &'static str {
        "dog"
    }
}

trait Describe {
    fn describe(&self) -> &'static str;
}
impl<T: Shape> Describe for T {
    fn describe(&self) -> &'static str {
        if self.area() > 20 { "big" } else { "small" }
    }
}

#[derive(Debug, Clone, Copy)]
struct Mask<V> {
    lo: V,
    hi: V,
}

impl<V: Copy + Into<u32>> Mask<V> {
    fn members(chunk: u32, masks: [Mask<V>; 2]) -> u32 {
        masks.iter().fold(chunk, |sum, mask| sum * 10 + mask.lo.into() + mask.hi.into())
    }
}

struct Teddy<V> {
    masks: [Mask<V>; 2],
}

impl<V: Copy + Into<u32>> Teddy<V> {
    fn find(&self, chunk: u32) -> u32 {
        Mask::members(chunk, self.masks)
    }
}

fn copy_masks<V: Copy>(masks: &[Mask<V>; 2]) -> [Mask<V>; 2] {
    *masks
}

fn copy_pair<V: Copy>(pair: &(Mask<V>, [Mask<V>; 1])) -> (Mask<V>, [Mask<V>; 1]) {
    *pair
}

/// A user implementation whose condition asks for Copy of the receiver's item.
trait Refill {
    fn refill(&mut self, source: &Self);
}

struct Bag<T> {
    item: T,
}

impl<T: Copy> Refill for Bag<T> {
    fn refill(&mut self, source: &Self) {
        self.item = source.item;
    }
}

/// The callable output `F: FnMut(&I::Item) -> K` fixes the call's `K`
/// through the caller's premise before the comparison closure looks up its
/// method on `&K`, as in itertools' `min_set_by_key`.
fn extremum_by<I, K, F, C>(mut items: I, mut key: F, mut compare: C) -> Option<I::Item>
where
    I: Iterator,
    F: FnMut(&I::Item) -> K,
    C: FnMut(&I::Item, &I::Item, &K, &K) -> core::cmp::Ordering,
{
    let mut best = items.next()?;
    let mut best_key = key(&best);
    for item in items {
        let item_key = key(&item);
        if compare(&item, &best, &item_key, &best_key).is_lt() {
            best = item;
            best_key = item_key;
        }
    }
    Some(best)
}

trait Extremum: Iterator {
    fn least_by_key<K: Ord, F: FnMut(&Self::Item) -> K>(self, key: F) -> Option<Self::Item>
    where
        Self: Sized,
    {
        extremum_by(self, key, |_, _, kx, ky| kx.cmp(ky))
    }

    fn greatest_by_key<K: PartialOrd, F: FnMut(&Self::Item) -> K>(self, key: F) -> Option<Self::Item>
    where
        Self: Sized,
    {
        extremum_by(self, key, |_, _, kx, ky| ky.partial_cmp(kx).unwrap_or(core::cmp::Ordering::Equal))
    }
}

impl<T: Iterator> Extremum for T {}

fn least_key<I: Iterator, K: Ord, F: FnMut(&I::Item) -> K>(items: I, key: F) -> Option<I::Item> {
    extremum_by(items, key, |_, _, kx, ky| kx.cmp(ky))
}

// The first operand supplies R. The second is a method item whose callback
// inputs and result name associated types of that same R.
trait Choose {
    type Player: Copy;
    type Entry;
    type Key;
    type Error;
    fn round(&self) -> Round<Self::Player, Self::Entry>;
    fn choose(
        &mut self,
        player: Self::Player,
        entries: &[&Self::Entry],
    ) -> Result<Option<Self::Key>, Self::Error>;
}

struct Round<P, T> {
    player: P,
    entry: T,
}

type Decision<R> = Option<Round<<R as Choose>::Player, <R as Choose>::Entry>>;

fn decide<R: Choose>(rules: &mut R) -> Result<Decision<R>, R::Error> {
    decide_with(rules, R::choose)
}

fn decide_with<R: Choose>(
    rules: &mut R,
    mut choose: impl FnMut(&mut R, R::Player, &[&R::Entry]) -> Result<Option<R::Key>, R::Error>,
) -> Result<Decision<R>, R::Error> {
    let round = rules.round();
    match choose(rules, round.player, &[&round.entry])? {
        Some(_) => Ok(Some(round)),
        None => Ok(None),
    }
}

struct First(u32);
impl Choose for First {
    type Player = u8;
    type Entry = u16;
    type Key = u32;
    type Error = ();
    fn round(&self) -> Round<u8, u16> {
        Round { player: 3, entry: 42 }
    }
    fn choose(&mut self, player: u8, entries: &[&u16]) -> Result<Option<u32>, ()> {
        self.0 = u32::from(*entries[0]) + u32::from(player);
        Ok(Some(self.0))
    }
}

// Only the forwarded callback exposes A. It is nested inside the success
// type and does not occur in the return type of either wrapper.
enum Batch<A, Q> {
    Apply(A),
    Ask(Q),
}

fn advance<S, A, Q, E>(
    state: &mut S,
    mut derive: impl FnMut(&S) -> Result<Batch<A, Q>, E>,
    mut apply: impl FnMut(&mut S, A) -> Result<(), E>,
    mut after: impl FnMut(&S) -> Result<Option<Q>, E>,
) -> Result<Option<Q>, E> {
    match derive(state)? {
        Batch::Apply(action) => {
            apply(state, action)?;
            after(state)
        }
        Batch::Ask(question) => Ok(Some(question)),
    }
}

fn forward<S, A, Q, E>(
    state: &mut S,
    derive: impl FnMut(&S) -> Result<Batch<A, Q>, E>,
    apply: impl FnMut(&mut S, A) -> Result<(), E>,
) -> Result<Option<Q>, E> {
    advance(state, derive, apply, |_| Ok(None))
}

fn batch(n: &u32) -> Result<Batch<u8, u16>, ()> {
    if *n == 10 {
        Ok(Batch::Apply(7))
    } else {
        Ok(Batch::Ask(42))
    }
}

fn add(state: &mut u32, n: u8) -> Result<(), ()> {
    *state += u32::from(n);
    Ok(())
}

fn run(out: &mut Out) -> fmt::Result {
    let mut state = 10;
    let applied = forward(&mut state, batch, add).unwrap();
    let asked = forward(&mut state, batch, add).unwrap();
    writeln!(out, "batch {} {} {}", state, applied.is_none(), asked.unwrap())?;
    let mut rules = First(0);
    let round = decide(&mut rules).unwrap().unwrap();
    writeln!(out, "method item {} {} {}", round.player, round.entry, rules.0)?;
    let square = Square(4);
    let rect = Rect { w: 3, h: 7 };
    let shapes: [&dyn Shape; 3] = [&square, &rect, &Square(1)];
    for shape in shapes {
        shape.describe(out)?;
        write!(out, " ")?;
    }
    writeln!(out, "total {}", total_area(&shapes))?;
    writeln!(out, "largest {} {}", largest(&square, &Square(5)).area(), largest(shapes[0], shapes[1]).name())?;
    writeln!(out, "blanket {} {}", Describe::describe(&square), Describe::describe(&rect))?;

    let a = Vec2 { x: 3, y: -4 };
    let b = Vec2 { x: 1, y: 2 };
    let mut c = a + b * 2 - -b;
    c += Vec2 { x: 10, y: 10 };
    c[1] *= 2;
    writeln!(out, "ops {:?} {} {} {} {:?}", c, a * b, c[0], c[1], !Flags(0b1010_0101))?;
    writeln!(out, "derive {} {} {:?} {:?} {:?}", a == b, a != a, Vec2::default(), a.max(b), a.cmp(&b))?;
    writeln!(out, "hash {:016x} {:016x} {}", hash_of(&a), hash_of("abc"), hash_of(&a) == hash_of(&Vec2 { x: 3, y: -4 }))?;
    writeln!(out, "hash {:016x} {:016x} {:016x}", hash_of(&(1u8, 'x', true)), hash_of(&[1u16, 2, 3][..]), hash_of(&Some(7u64)))?;

    let mut stack = Stack::<u16, 3>::new();
    writeln!(out, "stack {:?} {:?} {:?} {:?}", stack.push(5), stack.push(6), stack.push(7), stack.push(8))?;
    writeln!(out, "stack {:?} {:?} {} {}", stack.pop(), stack.first(), sum_first(&stack), <Stack<u8, 9> as Container>::CAPACITY)?;
    let distance: Meters<Metric> = Meters(1.25, PhantomData);
    writeln!(out, "phantom {} {}", distance.double().0, size_of::<Meters<Metric>>())?;

    let log = Cell::new(0);
    {
        let _first = Noisy { id: 1, log: &log };
        let second = Noisy { id: 2, log: &log };
        let _third = Noisy { id: 3, log: &log };
        drop(second);
        let moved = Noisy { id: 4, log: &log };
        let _kept = moved;
        let _ = Noisy { id: 5, log: &log };
        core::mem::forget(Noisy { id: 9, log: &log });
    }
    writeln!(out, "drop order {}", log.get())?;

    let offset = 10;
    writeln!(out, "closures {} {} {}", apply(|v| v * v, 7), apply(|v| v + offset, 7), apply(triple, 7))?;
    let mut collected = 0;
    apply_mut(|v| collected += v * v, 5);
    let text = "moved";
    let length = apply_once(move || text.len());
    writeln!(out, "closures {} {} {}", collected, length, apply_once(|| Vec2 { x: 1, y: 1 }).x)?;
    let add5 = adder(5);
    let pipeline = compose(add5, |v| v * 2);
    let stringly = compose(|v: u8| v as char, |c| c.is_ascii_uppercase());
    writeln!(out, "compose {} {} {} {}", pipeline(1), pipeline(-5), stringly(b'Q'), stringly(b'q'))?;
    let table: [(&str, fn(i32) -> i32); 3] = [("triple", triple), ("negate", |v| -v), ("abs", i32::abs)];
    for (name, function) in table {
        write!(out, "{}={} ", name, twice(function, -2))?;
    }
    writeln!(out)?;
    let dynamic: &dyn Fn(i32) -> i32 = &adder(100);
    let mut counter = 0;
    let mut bump = || {
        counter += 1;
        counter
    };
    let dyn_mut: &mut dyn FnMut() -> i32 = &mut bump;
    writeln!(out, "dyn {} {} {}", dynamic(1), dyn_mut(), dyn_mut())?;
    let numbers = evens(10);
    writeln!(out, "impl iter {} {:?}", numbers.clone().count(), numbers.last())?;
    Dog.speak(out)?;
    let named: &dyn Named = &Dog;
    writeln!(out, " / {} {}", named.title(), named.sound())?;
    writeln!(out, "sizes {} {} {}", size_of::<&dyn Shape>(), size_of::<&Square>(), size_of_val(&shapes))?;

    let teddy = Teddy { masks: [Mask { lo: 1u8, hi: 2 }, Mask { lo: 3, hi: 4 }] };
    let pair = (Mask { lo: 'a', hi: 'z' }, [Mask { lo: 'b', hi: 'y' }]);
    writeln!(out, "masks {} {:?} {:?}", teddy.find(5), copy_masks(&teddy.masks), copy_pair(&pair))?;
    // Each receiver's type still holds integer or float literals when its
    // method is looked up. Clone, Copy and Destruct of a tuple, an Option or
    // a literal follow from its elements, so lookup selects the method.
    let mut pair = (3, 4);
    pair.clone_from(&(1u8, 2u8));
    let mut mixed = (5, 'x');
    mixed.clone_from(&(6i64, 'y'));
    let mut rows = [(1, 2), (3, 4)];
    rows.clone_from(&[(5i8, 6i8), (7, 8)]);
    writeln!(out, "clone_from {:?} {:?} {:?}", pair, mixed, rows)?;
    let single = Some(7);
    let wide: Option<u16> = single.clone();
    let nested = Some((8, 9));
    let typed: Option<(i32, u64)> = nested.clone();
    let mut bag = Bag { item: (10, 11) };
    bag.refill(&Bag { item: (12u32, 13u32) });
    let mut real = Bag { item: 0.5 };
    real.refill(&Bag { item: 2.5f64 });
    writeln!(out, "literal receivers {:?} {:?} {:?} {}", wide, typed, bag.item, real.item)?;
    // A borrowed function item or stored closure is the callable parameter
    // itself. Its signature gives the bound's result at the call, before a
    // later use, an iterator over the result included, needs that type.
    let points = [Vec2 { x: 3, y: -4 }, Vec2 { x: -1, y: 5 }];
    let by_y = |v: &Vec2| v.y;
    writeln!(out, "borrowed callables {:?} {:?}", largest_by(&points, &weight), largest_by(&points, &by_y).map(|(y, v)| y * v.x))?;
    let pairs = [(2u8, 9u8), (7, 1)];
    let heaviest = keys_of(&points, &weight).into_iter().max();
    writeln!(out, "borrowed keys {:?} {:?} {}", heaviest, largest_by(&pairs, &first), keys_of(&pairs, &first).into_iter().sum::<u8>())?;
    let ledger = Ledger(&points);
    let mut calls = 0;
    let counted = forward_key(&points[1], |v| {
        calls += 1;
        v.x * 2
    });
    writeln!(out, "forwarded keys {} {} {} {}", ledger.is_sorted_by_key(|v| v.x), ledger.is_sorted_by_key(|v| v.y), counted, calls)?;
    let mut pairs = pairs_of::<(u8, u8), _>([1u8, 2, 3].into_iter());
    let mut single = pairs_of::<(u8,), _>([4u8].into_iter());
    write!(out, "normalized premises {:?} {:?} {:?} {:?}", pairs.next(), pairs.next(), pairs.next(), single.next())?;
    let mut block = BlockRng { results: <[u32; 4]>::default(), index: 4, core: Steps(0) };
    for _ in 0..6 {
        write!(out, " {}", block.next_word())?;
    }
    writeln!(out)?;
    let slots = Slots { items: [Keyed(5u8), Keyed(7), Keyed(9)] };
    writeln!(out, "settled keys {:?} {:?} {:?}", find_keyed(&slots, &Keyed(9)), slots.position(&Keyed(7)), find_keyed(&slots, &Keyed(1)))?;
    writeln!(out, "chained equalities {:?} {:?}", group_names([[None::<&str>]]), group_names([[None, Some("word")], [Some("x"), None]]))?;
    let least = [3u8, 1, 2].into_iter().least_by_key(|x| *x);
    let greatest = [1.5f32, 0.5, 2.5].into_iter().greatest_by_key(|x| *x);
    writeln!(out, "closure keys {:?} {:?} {:?}", least, greatest, least_key([(2u8, 'b'), (1, 'z'), (1, 'a')].into_iter(), |p| p.1))?;
    Ok(())
}
