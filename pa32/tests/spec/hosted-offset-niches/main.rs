use std::cell::{Cell, UnsafeCell};
use std::mem::{discriminant, size_of};

type Pair = (u32, bool);
static PAIRS: [Option<Pair>; 3] = [Some((5, false)), None, Some((8, true))];
const NONE: Option<Pair> = None;
const EMPTY: bool = NONE.is_none();

struct Ticket<'a> {
    id: u32,
    live: bool,
    count: &'a Cell<u32>,
}
impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.count.set(self.count.get() + self.id + u32::from(self.live));
    }
}

#[inline(never)]
fn sum(items: &[Option<Pair>]) -> u32 {
    let mut total = 0;
    for item in items {
        total += match *item {
            Some((n, true)) => n,
            Some((n, false)) => 2 * n,
            None => 1,
        };
    }
    total
}

fn main() {
    assert!(EMPTY);
    assert_eq!(size_of::<Option<Pair>>(), size_of::<Pair>());
    assert_eq!(size_of::<Option<Option<Pair>>>(), size_of::<Pair>());
    assert_eq!(size_of::<Option<UnsafeCell<bool>>>(), 2);
    assert_eq!(sum(&PAIRS), 19);
    assert_eq!(discriminant(&PAIRS[1]), discriminant(&NONE));
    assert_ne!(discriminant(&PAIRS[0]), discriminant(&NONE));
    let count = Cell::new(0);
    {
        let mut value = Some(Ticket { id: 6, live: true, count: &count });
        assert_eq!(size_of::<Option<Ticket>>(), size_of::<Ticket>());
        let taken = value.take();
        assert!(value.is_none());
        assert_eq!(taken.unwrap().id, 6);
    }
    assert_eq!(count.get(), 7);
}
