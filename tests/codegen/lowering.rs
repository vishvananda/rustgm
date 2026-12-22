// Generated-code cases modelled on what a compiler's own source does
// (`bench.py`): each prints a checksum, which must be rustc's.
// Usage: program CASE.
use std::collections::{BTreeMap, HashMap};
use std::hint::black_box;

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Hash map probes, hits and misses, by a multiplicative hash.
fn lookup() -> u64 {
    #[derive(Default, Clone)]
    struct Fast(u64);
    impl std::hash::Hasher for Fast {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.write_u64(b as u64);
            }
        }
        fn write_u32(&mut self, x: u32) {
            self.write_u64(x as u64);
        }
        fn write_u64(&mut self, x: u64) {
            self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    type Map = HashMap<(u32, u32), u32, std::hash::BuildHasherDefault<Fast>>;
    let mut map = Map::default();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut sum = 0u64;
    for i in 0..60_000u32 {
        map.insert((next(&mut state) as u32 % 50_000, i & 7), i);
    }
    for _ in 0..2_000_000 {
        let key = next(&mut state);
        if let Some(&v) = map.get(&(key as u32 % 50_000, (key >> 32) as u32 & 7)) {
            sum = sum.wrapping_add(v as u64);
        }
    }
    sum
}

/// Table growth: inserts into empty maps of several sizes.
fn insert() -> u64 {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut sum = 0u64;
    for round in 0..60u64 {
        let mut map: HashMap<u64, [u32; 3]> = HashMap::new();
        for i in 0..(round * 137) {
            map.entry(next(&mut state) >> 40).or_insert([i as u32; 3])[1] += 1;
        }
        sum = sum.wrapping_add(map.values().map(|v| v[1] as u64).sum::<u64>());
    }
    sum
}

/// Substring searches in short lines, most of them misses.
fn contains() -> u64 {
    let lines: Vec<String> = (0..2000).map(|i| format!("    pub fn item_{i}(&self, value: u{}) -> Option<Ty>;", 8 << (i % 4))).collect();
    let mut sum = 0;
    for _ in 0..60 {
        for line in &lines {
            for needle in ["unsafe", "u32", "_19", "->", "Option<T"] {
                sum += black_box(line.as_str()).contains(black_box(needle)) as u64;
            }
        }
    }
    sum
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Id(u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Node {
    Leaf(u32),
    Pair(Id, Id),
    Neg(Id),
    Empty,
}

struct Arena {
    nodes: Vec<Node>,
}

impl Arena {
    #[inline(never)]
    fn get(&self, id: Id) -> Node {
        self.nodes[id.0 as usize]
    }

    #[inline(never)]
    fn push(&mut self, node: Node) -> Id {
        self.nodes.push(node);
        Id(self.nodes.len() as u32 - 1)
    }

    #[inline(never)]
    fn first(&self, id: Id) -> Option<Id> {
        match self.get(id) {
            Node::Pair(a, _) | Node::Neg(a) => Some(a),
            _ => None,
        }
    }

    #[inline(never)]
    fn eval(&self, id: Id) -> Result<u64, Id> {
        Ok(match self.get(id) {
            Node::Leaf(x) => x as u64,
            Node::Pair(a, b) => self.eval(a)?.wrapping_mul(31).wrapping_add(self.eval(b)?),
            Node::Neg(a) => self.eval(a)?.wrapping_neg(),
            Node::Empty => return Err(id),
        })
    }
}

/// Small aggregates by value: index newtypes, tagged nodes, options and
/// results across calls that are not inlined.
fn tree() -> u64 {
    let mut arena = Arena { nodes: Vec::new() };
    let mut state = 0x1234_5678_9abc_def1u64;
    let mut roots = vec![arena.push(Node::Leaf(1)), arena.push(Node::Empty)];
    for i in 0..4000u32 {
        let a = roots[next(&mut state) as usize % roots.len()];
        let b = roots[roots.len() - 1 - next(&mut state) as usize % roots.len().min(4)];
        let node = match i % 5 {
            0 | 1 => Node::Leaf(i),
            2 => Node::Neg(a),
            _ => Node::Pair(a, if i % 97 == 0 { b } else { Id(0) }),
        };
        let id = arena.push(node);
        roots.push(id);
    }
    let mut sum = 0u64;
    for _ in 0..40 {
        for &root in &roots {
            sum = match arena.eval(root) {
                Ok(x) => sum.wrapping_add(x),
                Err(Id(at)) => sum.rotate_left(at % 7),
            };
            let mut at = Some(root);
            while let Some(id) = at {
                sum = sum.wrapping_add(id.0 as u64);
                at = arena.first(id);
            }
        }
    }
    sum
}

/// Slices and strings passed whole, bytes scanned by an iterator.
fn words() -> u64 {
    #[inline(never)]
    fn hash(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
    }
    #[inline(never)]
    fn word(text: &str, at: usize) -> Option<(&str, usize)> {
        let rest = &text.as_bytes()[at..];
        let start = rest.iter().position(|b| b.is_ascii_alphanumeric())?;
        let len = rest[start..].iter().position(|b| !b.is_ascii_alphanumeric()).unwrap_or(rest.len() - start);
        Some((&text[at + start..at + start + len], at + start + len))
    }
    let text: String = (0..3000).map(|i| format!("let x{i} = f(a{}, {});\n", i % 13, i * 7)).collect();
    let mut sum = 0u64;
    for _ in 0..12 {
        let mut at = 0;
        while let Some((w, end)) = word(&text, at) {
            sum = sum.wrapping_add(hash(w.as_bytes()));
            at = end;
        }
    }
    sum
}

/// Vectors grown, truncated, cloned, sorted.
fn vectors() -> u64 {
    let mut state = 0xdead_beef_cafe_f00du64;
    let mut sum = 0u64;
    for round in 0..300usize {
        let mut v: Vec<(u32, u32)> = Vec::new();
        for _ in 0..500 + round {
            v.push((next(&mut state) as u32 % 1000, round as u32));
        }
        v.sort();
        v.dedup();
        let mut w = v.clone();
        w.retain(|p| p.0 & 3 != 0);
        w.extend_from_slice(&v[..v.len() / 2]);
        w.resize(w.len() + 100, (7, 9));
        w.truncate(400);
        sum = w.iter().fold(sum, |s, p| s.wrapping_mul(31).wrapping_add(p.0 as u64 ^ p.1 as u64));
    }
    sum
}

/// Ordered maps, boxes and formatting.
fn library() -> u64 {
    let mut state = 0x0bad_cafe_1234_5678u64;
    let mut map: BTreeMap<u32, Box<String>> = BTreeMap::new();
    let mut sum = 0u64;
    for i in 0..20_000u32 {
        let key = next(&mut state) as u32 % 5000;
        if i % 3 == 0 {
            if let Some(old) = map.remove(&key) {
                sum = sum.wrapping_add(old.len() as u64);
            }
        } else {
            map.insert(key, Box::new(format!("{key}:{i:#x}")));
        }
    }
    map.iter().fold(sum, |s, (k, v)| s.wrapping_mul(33).wrapping_add(*k as u64 + v.len() as u64))
}

fn main() {
    let case = std::env::args().nth(1).unwrap_or_default();
    let sum = match case.as_str() {
        "lookup" => lookup(),
        "insert" => insert(),
        "contains" => contains(),
        "tree" => tree(),
        "words" => words(),
        "vectors" => vectors(),
        "library" => library(),
        _ => panic!("unknown case"),
    };
    println!("{case} {sum:016x}");
}
