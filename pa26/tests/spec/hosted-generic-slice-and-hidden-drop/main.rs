use std::cell::Cell;

struct Tracked<'a>(&'a Cell<usize>);

impl Drop for Tracked<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

struct Wrap<T> {
    inner: T,
}

struct Node<S> {
    head: S,
    next: Option<Box<Node<S>>>,
}

// Generic aggregate whose drop glue is only reachable through a raw pointer
// plus a parameterized field (mirroring itertools KMergeBy/Heap nodes).
struct HiddenDrop<S> {
    cursor: *mut Node<S>,
    items: Vec<Node<S>>,
}

impl<S> HiddenDrop<S> {
    fn new(first: S, second: S) -> Self {
        let mut items = Vec::new();
        items.push(Node {
            head: first,
            next: Some(Box::new(Node {
                head: second,
                next: None,
            })),
        });
        let cursor = items.as_mut_ptr();
        Self { cursor, items }
    }

    fn count(&self) -> usize {
        if self.cursor.is_null() {
            0
        } else {
            self.items.len()
        }
    }
}

fn drop_generic_slice<'a>(drops: &'a Cell<usize>) -> usize {
    let boxed: Box<[Wrap<Tracked<'a>>]> = vec![
        Wrap {
            inner: Tracked(drops),
        },
        Wrap {
            inner: Tracked(drops),
        },
    ]
    .into_boxed_slice();
    let len = boxed.len();
    drop(boxed);
    len
}

fn main() {
    let slice_needs = std::mem::needs_drop::<[Wrap<Tracked<'_>>]>();
    let copy_slice_needs = std::mem::needs_drop::<[Wrap<u32>]>();
    let hidden_needs = std::mem::needs_drop::<HiddenDrop<Tracked<'_>>>();
    assert!(slice_needs);
    assert!(!copy_slice_needs);
    assert!(hidden_needs);

    let drops = Cell::new(0usize);
    let len = drop_generic_slice(&drops);
    assert_eq!(len, 2);
    assert_eq!(drops.get(), 2);

    let hidden_drops = Cell::new(0usize);
    {
        let h = HiddenDrop::new(Tracked(&hidden_drops), Tracked(&hidden_drops));
        assert_eq!(h.count(), 1);
    }
    assert_eq!(hidden_drops.get(), 2);

    println!(
        "{} {} {} {} {}",
        slice_needs,
        copy_slice_needs,
        hidden_needs,
        drops.get(),
        hidden_drops.get()
    );
}
