// The driver passes one operation at a time. Only the outer loop is opaque.
use models::{Change, Cursor, Entry, History, Id, Position, Stamp};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::hint::black_box;

fn scan(bytes: &[u8]) -> usize {
    let mut input = Cursor { bytes, index: 0 };
    let mut n = 0;
    while let Some(byte) = input.peek().unwrap() {
        n += usize::from(byte == b' ');
        input.index += 1;
    }
    n
}

#[derive(Clone)]
struct Record {
    values: Vec<u64>,
    tags: Vec<u16>,
    name: String,
    parent: Option<u32>,
}

fn tree(n: usize) -> u64 {
    let mut table = BTreeMap::new();
    for id in 0..64u32 {
        table.insert(
            id,
            Record {
                values: vec![u64::from(id); (id % 5) as usize],
                tags: vec![id as u16; 2],
                name: format!("row-{id}"),
                parent: id.checked_sub(1),
            },
        );
    }
    let mut sum = 0;
    for _ in 0..n {
        let copy = black_box(black_box(&table).clone());
        for record in copy.values() {
            sum += record.values.len() as u64
                + u64::from(record.tags[0])
                + record.name.len() as u64
                + u64::from(record.parent.unwrap_or(0));
        }
    }
    sum
}

fn rows(n: usize, width: usize) -> u64 {
    let source: Vec<_> = (0..512u64).map(|id| vec![id; width]).collect();
    let mut sum = 0;
    for _ in 0..n {
        let copy = black_box(black_box(&source).clone());
        for row in copy {
            sum += 1 + row.iter().sum::<u64>();
        }
    }
    sum
}

fn initial() -> Position {
    let entries = (0..192u32)
        .map(|i| Entry {
            owner: Id(i % 4),
            flags: i,
            stamps: [Stamp {
                when: u64::from(i),
                who: Id(i),
                value: i.checked_sub(3),
            }; 48],
        })
        .collect();
    let mut queues = vec![Vec::new(); 32];
    for id in 0..192u32 {
        queues[(id % 4) as usize].push(Id(id));
    }
    let history = History(vec![Change::Added(Id(4))]);
    Position {
        entries,
        queues,
        history,
    }
}

fn lookup(position: &Position, rounds: usize) -> u64 {
    let mut sum = 0;
    for _ in 0..rounds {
        for queue in black_box(&position.queues) {
            for &id in queue {
                let item = position.get(id);
                sum += u64::from(item.flags) + item.stamps[0].when;
            }
        }
    }
    sum
}

fn restore(position: &mut Position, id: Id) -> u64 {
    let item = &mut position.entries[id.index()];
    position.history.0.push(Change::Saved(id, Box::new(*item)));
    item.flags ^= 7;
    let value = black_box(&*position).get(id).flags;
    let change = black_box(position.history.0.pop().unwrap());
    match change {
        Change::Saved(index, previous) => position.entries[index.index()] = *previous,
        Change::Added(_) | Change::Removed(_) => unreachable!(),
    }
    u64::from(value)
}

fn run(name: &str, n: usize) -> u64 {
    let mut sum = 0u64;
    match name {
        "control" => {
            sum = black_box(73);
            for _ in 0..n {
                sum = sum.wrapping_mul(74_965) ^ (sum >> 13);
            }
        }
        "scan" => {
            let bytes: Vec<_> = (0..97)
                .map(|i| if i % 7 == 2 { b' ' } else { b'0' })
                .collect();
            for _ in 0..n {
                sum += scan(black_box(&bytes)) as u64;
            }
        }
        "empty" => return rows(n, 0),
        "rows" => return rows(n, 4),
        "tree" => return tree(n),
        "lookup" => return lookup(&initial(), n),
        "active" => {
            let mut state = initial();
            state.queues[8] = (0..192).map(Id).collect();
            for _ in 0..n {
                for &id in black_box(&state).active() {
                    let item = state.get(id);
                    sum += u64::from(item.flags) + u64::from(item.owner.0);
                }
            }
        }
        "snapshot" => {
            let state = initial();
            for i in 0..n {
                let copy = black_box(black_box(&state).clone());
                assert!(copy.history.0.is_empty());
                sum += copy.entries[i % copy.entries.len()].stamps[1].when
                    + copy.queues[0].len() as u64;
            }
        }
        "hash" => {
            let state = initial();
            for _ in 0..n {
                let mut h = DefaultHasher::new();
                black_box(&state.entries).hash(&mut h);
                sum = sum.wrapping_add(h.finish());
            }
        }
        "undo" => {
            let mut state = initial();
            for i in 0..n {
                sum += restore(&mut state, Id((i % 192) as u32));
            }
            assert!(
                state
                    .entries
                    .iter()
                    .enumerate()
                    .all(|(i, e)| e.flags as usize == i)
            );
            assert_eq!(state.history.0.len(), 1);
        }
        _ => panic!("unknown operation"),
    }
    sum
}

fn main() {
    let mut args = std::env::args().skip(1);
    let name = args.next().unwrap();
    let n = args.next().unwrap().parse().unwrap();
    println!("{}", run(&name, n));
}
