// The empty assembly inside black_box either shares the update's caller
// or runs in a separate function. Both versions must restore every record.
use models::{Change, Entry, History, Id, Position, Stamp};

#[cfg(not(barrier_call))]
use std::hint::black_box;

#[cfg(barrier_call)]
#[inline(never)]
fn black_box<T>(value: T) -> T {
    std::hint::black_box(value)
}

fn update(state: &mut Position, id: Id, change: impl FnOnce(&mut Entry)) {
    let item = &mut state.entries[id.index()];
    let saved = *item;
    change(item);
    if item.flags != saved.flags {
        state.history.0.push(Change::Saved(id, Box::new(saved)));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let _operation = args.next().unwrap();
    let rounds: usize = args.next().unwrap().parse().unwrap();
    let mut state = Position {
        entries: Vec::new(),
        queues: Vec::new(),
        history: History(Vec::new()),
    };
    for i in 0..192u32 {
        state.entries.push(Entry {
            owner: Id(i % 4),
            flags: i,
            stamps: [Stamp {
                when: u64::from(i),
                who: Id(i),
                value: i.checked_sub(3),
            }; 48],
        });
    }

    let mut sum = 0u64;
    for i in 0..rounds {
        let id = Id((i % 192) as u32);
        update(&mut state, id, |entry| entry.flags ^= 7);
        let changed = black_box(&state).get(id);
        sum += u64::from(changed.flags) + changed.stamps[0].when;
        match state.history.0.pop().unwrap() {
            Change::Saved(index, previous) => state.entries[index.index()] = *previous,
            _ => unreachable!(),
        }
    }
    assert!(state.history.0.is_empty());
    for (i, item) in state.entries.iter().enumerate() {
        assert_eq!(item.flags, i as u32);
        assert_eq!(item.stamps[47].when, i as u64);
    }
    println!("{sum}");
}
