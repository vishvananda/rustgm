// An unsuffixed index operand takes the input type of the one `Index`
// implementation that an integer can satisfy. rustc selects the operator's
// obligation before it normalizes `Index::Output`, so a generic
// implementation fixes the literal as a non-generic one does.
use core::ops::{Index, IndexMut, Range};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Chunk<T>([T; 3]);

impl<T> Index<usize> for Chunk<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.0[i]
    }
}

impl<T> IndexMut<usize> for Chunk<T> {
    fn index_mut(&mut self, i: usize) -> &mut T {
        &mut self.0[i]
    }
}

// Beside a range input and a non-numeric input, a literal still selects
// `usize`, and the range's literals select `Range<usize>`.
struct Key;

struct Wide<T>([T; 3]);

impl<T> Index<usize> for Wide<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.0[i]
    }
}

impl<T> Index<Range<usize>> for Wide<T> {
    type Output = [T];
    fn index(&self, range: Range<usize>) -> &[T] {
        &self.0[range]
    }
}

impl<T> Index<Key> for Wide<T> {
    type Output = T;
    fn index(&self, _: Key) -> &T {
        &self.0[2]
    }
}

// A narrower input makes the literal a `u8`.
struct Small<T>([T; 3]);

impl<T> Index<u8> for Small<T> {
    type Output = T;
    fn index(&self, i: u8) -> &T {
        &self.0[i as usize]
    }
}

struct Bytes([u8; 3]);

impl Index<usize> for Bytes {
    type Output = u8;
    fn index(&self, i: usize) -> &u8 {
        &self.0[i]
    }
}

fn second<T: Copy>(chunk: &Chunk<T>) -> T {
    chunk[1]
}

fn main() {
    let mut c = Chunk([1u8, 2, 3]);
    check(c[1] == 2);
    let annotated: Chunk<u16> = Chunk([4, 5, 6]);
    check(annotated[2] == 6);
    check(second(&c) == 2);
    let i = 1;
    check(c[i] == 2);
    let j = i + 1;
    check(c[j] == 3);
    c[0] = 7;
    c[1] += 1;
    let last = &mut c[2];
    *last = 9;
    check(c[0] == 7 && c[1] == 3 && c[2] == 9);
    let grid = Chunk([Chunk([1u8, 2, 3]), Chunk([4, 5, 6]), Chunk([7, 8, 9])]);
    check(grid[1][2] == 6);
    let wide = Wide([1u8, 2, 3]);
    check(wide[1] == 2 && wide[Key] == 3);
    check(wide[1..3].len() == 2 && wide[0..2][1] == 2);
    let small = Small([1u8, 2, 3]);
    let narrow: u8 = 1;
    check(small[2] == 3 && small[narrow] == 2);
    let bytes = Bytes([1, 2, 3]);
    check(bytes[2] == 3);
}
