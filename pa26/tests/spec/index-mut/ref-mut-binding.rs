// A `ref mut` binding makes its scrutinee or initializer a mutable place, so
// an overloaded index there selects `IndexMut`, as `&mut v[i]` does.
use core::ops::{Index, IndexMut};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn value(slot: Option<u8>) -> u8 {
    match slot {
        Some(x) => x,
        None => 0,
    }
}

struct Chunk<T>([T; 2]);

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

struct Shared<T>([T; 2]);

impl<T> Index<usize> for Shared<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        &self.0[i]
    }
}

struct Node {
    children: Chunk<Option<u8>>,
}

impl Node {
    fn bump(&mut self, index: usize) -> u8 {
        match self.children[index] {
            None => 0,
            Some(ref mut child) => {
                *child += 1;
                *child
            }
        }
    }
}

struct Pair {
    left: u8,
    right: u8,
}

struct Refs<'a>([&'a mut u8; 2]);

impl<'a> Index<usize> for Refs<'a> {
    type Output = &'a mut u8;
    fn index(&self, i: usize) -> &&'a mut u8 {
        &self.0[i]
    }
}

impl<'a> IndexMut<usize> for Refs<'a> {
    fn index_mut(&mut self, i: usize) -> &mut &'a mut u8 {
        &mut self.0[i]
    }
}

fn add(x: &mut u8) {
    *x += 1;
}

fn first(c: &mut Chunk<Option<u8>>, i: usize) -> u8 {
    let Some(ref mut x) = c[i] else {
        return 0;
    };
    *x += 1;
    *x
}

fn main() {
    let (zero, one): (usize, usize) = (0, 1);

    let mut node = Node { children: Chunk([None, Some(4)]) };
    check(node.bump(one) == 5 && node.bump(zero) == 0);

    let mut bytes = Chunk([1u8, 2]);
    let ref mut x = bytes[zero];
    *x += 6;
    check(bytes.0[0] == 7 && bytes.0[1] == 2);

    let mut c = Chunk([Some(7u8), Some(4)]);
    if let Some(ref mut y) = c[one] {
        *y += 2;
    }
    check(value(c.0[0]) == 7 && value(c.0[1]) == 6);
    check(first(&mut c, one) == 7);
    while let Some(ref mut n) = c[zero] {
        *n -= 1;
        if *n == 5 {
            break;
        }
    }
    check(value(c.0[0]) == 5);

    let mut grid = Chunk([Chunk([None, Some(1u8)]), Chunk([Some(2), None])]);
    match grid[zero][one] {
        Some(ref mut cell) => *cell += 1,
        None => {}
    }
    check(value(grid.0[0].0[1]) == 2);

    let mut pairs = Chunk([Pair { left: 1, right: 2 }, Pair { left: 3, right: 4 }]);
    match pairs[one] {
        Pair { ref mut left, right } => *left += right,
    }
    check(pairs.0[1].left == 7 && pairs.0[0].right == 2);

    let mut slots = Chunk([Some(3u8), None]);
    match slots[zero] {
        ref mut whole @ Some(_) => *whole = None,
        _ => {}
    }
    check(value(slots.0[0]) == 0);

    let mut counted = Chunk([None, Some(1u8)]);
    let mut step = || match counted[one] {
        Some(ref mut n) => *n += 1,
        None => {}
    };
    step();
    step();
    check(value(counted.0[1]) == 3);

    let (mut a, mut b) = (1u8, 2u8);
    {
        let mut refs = Refs([&mut a, &mut b]);
        *refs[zero] = 5;
        add(&mut *refs[one]);
        let ref mut deref = *refs[zero];
        *deref += 1;
    }
    check(a == 6 && b == 3);

    let shared = Shared([None, Some(9u8)]);
    let read = match shared[one] {
        Some(ref n) => *n,
        None => 0,
    };
    let ref empty = shared[zero];
    check(read == 9 && value(*empty) == 0);
}
