use std::cell::Cell;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};

struct Item<'a>(u8, &'a Cell<u32>);

impl Drop for Item<'_> {
    fn drop(&mut self) {
        self.1.set(self.1.get() | 1 << self.0);
    }
}

fn main() {
    let drops = Cell::new(0);
    let mut deque: VecDeque<_> = [2, 4, 7].into_iter().map(|n| Item(n, &drops)).collect();
    deque.push_front(Item(1, &drops));
    let mut owned = deque.into_iter();
    let front = owned.next().expect("front");
    let back = owned.next_back().expect("back");
    let got = (front.0, back.0);
    drop(owned);
    assert_eq!(drops.get(), (1 << 2) | (1 << 4));
    drop((front, back));
    assert_eq!(drops.get(), 150);

    let map: BTreeMap<_, _> = [(5, 9), (2, 3), (4, 7)].into_iter().collect();
    let ordered = map
        .into_iter()
        .fold(0, |order, (k, v)| order * 100 + k * 10 + v);
    let heap: BinaryHeap<_> = [9, 3, 5].into_iter().collect();
    let head = heap.peek().copied().expect("heap head");
    println!("{} {} {ordered} {head}", got.0, got.1);
}
