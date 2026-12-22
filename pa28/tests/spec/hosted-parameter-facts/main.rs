// What a procedure states of its pointer parameters (src/lower/facts.rs)
// and the programs that would go wrong were it stated of more: values
// changed through a shared cell, a value that points into itself, a result
// written while the arguments it is computed from are read.
use std::cell::{Cell, RefCell, UnsafeCell};
use std::hint::black_box;
use std::marker::PhantomPinned;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Block([u64; 5]);

/// Points into itself once pinned.
struct Knot {
    value: u64,
    itself: *mut u64,
    _pin: PhantomPinned,
}
/// A type argument alone makes it pinned.
struct Marked<T> {
    value: u64,
    itself: *mut u64,
    _of: std::marker::PhantomData<T>,
}

#[unsafe(no_mangle)]
#[inline(never)]
fn shared(a: &Block, out: &mut u64) -> u64 {
    let first = a.0[0];
    *out += 1;
    first + a.0[0]
}
#[unsafe(no_mangle)]
#[inline(never)]
fn exclusive(a: &mut Block, b: &mut Block) -> u64 {
    a.0[0] += 1;
    b.0[0] += 10;
    a.0[0]
}
#[unsafe(no_mangle)]
#[inline(never)]
fn cells(a: &Cell<u64>, b: &Cell<u64>) -> u64 {
    a.set(a.get() + 1);
    b.set(b.get() + 10);
    a.get()
}
#[unsafe(no_mangle)]
#[inline(never)]
fn counted(a: &AtomicU32, b: &AtomicU32) -> u32 {
    a.store(1, Ordering::Relaxed);
    b.store(2, Ordering::Relaxed);
    a.load(Ordering::Relaxed)
}
#[unsafe(no_mangle)]
#[inline(never)]
fn knotted(k: &mut Knot) -> u64 {
    k.value = 1;
    unsafe { *k.itself = 2 };
    k.value
}
#[unsafe(no_mangle)]
#[inline(never)]
fn marked(k: &mut Marked<PhantomPinned>) -> u64 {
    k.value = 1;
    unsafe { *k.itself = 2 };
    k.value
}
#[unsafe(no_mangle)]
#[inline(never)]
fn whole(x: Block, y: &Block) -> Block {
    Block([x.0[4] + y.0[0], x.0[3], x.0[2] + y.0[2], x.0[1], x.0[0]])
}
#[unsafe(no_mangle)]
#[inline(never)]
fn unsized_ones(text: &str, items: &mut [u64], any: &dyn Fn(u64) -> u64) -> u64 {
    items[0] += text.len() as u64;
    any(items[0])
}
#[unsafe(no_mangle)]
#[inline(never)]
fn empty(unit: &(), none: &mut [u64; 0]) -> usize {
    std::mem::size_of_val(unit) + none.len()
}
#[unsafe(no_mangle)]
#[inline(never)]
fn raw(a: *mut u64, b: *mut u64) -> u64 {
    unsafe {
        *a = 1;
        *b = 2;
        *a
    }
}

struct Shapes {
    of: Vec<Block>,
}
impl Shapes {
    /// The receiver's own storage is behind it, not in it.
    #[inline(never)]
    fn grow(&mut self, by: &Block) -> Block {
        let last = *self.of.last().unwrap();
        self.of.push(whole(last, by));
        self.of.reserve(100);
        self.of[self.of.len() - 1]
    }
}

/// A result assigned over what it was computed from.
fn over() {
    let mut x = black_box(Block([1, 2, 3, 4, 5]));
    for _ in 0..3 {
        x = whole(x, &x);
    }
    println!("{x:?}");
    let mut row = [x; 3];
    row[1] = whole(row[0], &row[1]);
    row[0] = whole(row[1], &row[2]);
    let [a, b, _] = &mut row;
    println!("{} {}", exclusive(a, b), exclusive(b, a));
    std::mem::swap(a, b);
    println!("{row:?}");
    let mut shapes = Shapes { of: vec![x] };
    let by = shapes.of[0];
    println!("{:?} {:?}", shapes.grow(&by), shapes.grow(&Block([1; 5])));
    println!("{}", shapes.of.len());
}

/// A shared reference to a value whose owner is dropped while the callee
/// runs, and one to a value replaced through its cell.
fn cellular() {
    let cell = Cell::new(5);
    println!("{} {}", cells(&cell, &cell), cell.get());
    let count = AtomicU32::new(0);
    println!("{}", counted(&count, &count));
    let nested = RefCell::new(vec![Block([7; 5])]);
    #[inline(never)]
    fn replace(cell: &RefCell<Vec<Block>>, first: u64) -> u64 {
        let before = cell.borrow()[0].0[0];
        cell.replace(vec![Block([first; 5])]);
        before * 100 + cell.borrow()[0].0[0]
    }
    println!("{}", replace(&nested, 9));
    let owned = UnsafeCell::new(Block([3; 5]));
    #[inline(never)]
    fn both(a: &UnsafeCell<Block>, b: &UnsafeCell<Block>) -> u64 {
        unsafe {
            (*a.get()).0[1] = 4;
            (*b.get()).0[1] = 5;
            (*a.get()).0[1]
        }
    }
    println!("{}", both(&owned, &owned));
}

fn pinned() {
    let mut knot = Box::pin(Knot { value: 0, itself: std::ptr::null_mut(), _pin: PhantomPinned });
    let k = unsafe { Pin::as_mut(&mut knot).get_unchecked_mut() };
    k.itself = &raw mut k.value;
    println!("{}", knotted(k));
    let mut mark: Marked<PhantomPinned> =
        Marked { value: 0, itself: std::ptr::null_mut(), _of: std::marker::PhantomData };
    let place = &raw mut mark;
    unsafe {
        (*place).itself = &raw mut (*place).value;
        println!("{}", marked(&mut *place));
    }
}

/// A result that becomes part of a larger value: the leaves of a cloned
/// tuple or environment, beside the ones copied whole before them.
#[unsafe(no_mangle)]
#[inline(never)]
fn keyed(key: &(u32, Vec<Block>)) -> (u32, Vec<Block>) {
    key.clone()
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Field(u32),
    Elements(u32, u32),
    Deref,
}
#[inline(never)]
fn noted(rows: &mut Vec<(u32, Vec<Step>)>, root: u32, row: &[Step]) {
    let key = (root, row.to_vec());
    if !rows.contains(&key) {
        rows.push(key.clone());
        rows.push(key);
    }
}
#[inline(never)]
fn cloned_twice<F: Fn(u64) -> u64 + Clone>(f: &F) -> (F, F) {
    let pair = (f.clone(), f.clone());
    pair.clone()
}

fn parts() {
    println!("{:?}", keyed(&(6, vec![Block([1; 5])])));
    let mut rows = Vec::new();
    for root in 5..8 {
        noted(&mut rows, root, &[Step::Field(1), Step::Elements(2, root), Step::Deref]);
    }
    println!("{rows:?}");
    let nested = (1u8, (String::from("in"), 2u64, vec![3u8]), 4u16, Some(String::from("out")));
    println!("{:?}", black_box(&nested).clone());
    let (words, step, more) = (vec![1u64, 2, 3], black_box(7u64), vec![9u64]);
    let (f, g) = cloned_twice(&move |x| words[x as usize % 3] * step + more[0]);
    println!("{} {}", f(1), g(2));
}

fn main() {
    let mut n = 3;
    println!("{} {n}", shared(&Block([8; 5]), &mut n));
    over();
    cellular();
    pinned();
    parts();
    let mut items = [1, 2];
    println!("{}", unsized_ones("abc", &mut items, &|x| x * 2));
    println!("{}", empty(&(), &mut []));
    let mut word = 0;
    let at = &raw mut word;
    println!("{}", raw(at, at));
}
