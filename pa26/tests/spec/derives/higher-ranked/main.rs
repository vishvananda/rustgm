use std::hash::{Hash, Hasher};

trait Probe<'a> {
    fn tag(&'a self) -> u32;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Atom(u32);

impl<'a> Probe<'a> for Atom {
    fn tag(&'a self) -> u32 {
        self.0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct InlineBound<T: for<'a> Probe<'a>> {
    inner: T,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum WhereBound<T>
where
    T: for<'a> Probe<'a>,
{
    Empty,
    Value(T),
}

#[derive(Clone, Copy)]
struct FnHolder<T>
where
    for<'a> T: Probe<'a>,
{
    item: T,
    check: for<'a> fn(&'a T) -> u32,
}

struct SumHasher(u64);
impl Hasher for SumHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.wrapping_mul(131).wrapping_add(u64::from(b));
        }
    }
}

fn read_tag<T>(value: &T) -> u32
where
    for<'a> T: Probe<'a>,
{
    value.tag()
}

fn main() {
    let a = InlineBound { inner: Atom(7) };
    let b = a.clone();
    let d = InlineBound::<Atom>::default();
    let mut h1 = SumHasher(0);
    let mut h2 = SumHasher(0);
    a.hash(&mut h1);
    b.hash(&mut h2);

    let e1 = WhereBound::Value(Atom(12));
    let e2 = WhereBound::<Atom>::Empty;
    let holder = FnHolder {
        item: Atom(9),
        check: read_tag::<Atom>,
    };
    let holder2 = holder.clone();

    println!(
        "{:?} {:?} eq={} hash_eq={} ord={} enum={:?} fn={} item_eq={}",
        a,
        d,
        a == b,
        h1.finish() == h2.finish(),
        e2 < e1,
        e1.clone(),
        (holder2.check)(&holder2.item),
        holder.item == holder2.item,
    );
}
