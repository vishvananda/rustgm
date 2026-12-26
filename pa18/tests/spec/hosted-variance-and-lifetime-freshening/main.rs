use std::cell::Cell;
use std::marker::PhantomData;

// 1. Invariant variance composition (cipher)
struct Invariant<'a>(PhantomData<Cell<&'a str>>);

struct CovariantOverInvariant<'a> {
    inner: Invariant<'a>,
}

fn accept_invariant<'a>(x: CovariantOverInvariant<'a>) -> CovariantOverInvariant<'a> {
    x
}

#[cfg(invariant_reject)]
fn bad_shorten_invariant<'long: 'short, 'short>(
    x: CovariantOverInvariant<'long>,
) -> CovariantOverInvariant<'short> {
    x
}

// 2. Covariant result hint freshening (clap)
fn borrow_hint<'a>(s: &'a str) -> Option<&'a str> {
    let out: Option<&'a str> = Some(s);
    out
}

// 3. Unannotated non-empty array local lifetime freshening in a loop (plotters)
fn loop_array_refs(items: &[i32]) -> i32 {
    let mut total = 0;
    for chunk in items.chunks_exact(3) {
        let triple = [&chunk[0], &chunk[1], &chunk[2]];
        total += *triple[0] + *triple[1] + *triple[2];
    }
    total
}

// 4. Open tuple / if-match fresh generic inputs (url / term-transcript)
fn tuple_eq_refs(a: &str, b: &str) -> bool {
    let pair = (a, b);
    pair == ("hi", "there")
}

fn branch_refs<'a>(flag: bool, a: &'a str, b: &'a str) -> &'a str {
    let chosen = if flag { a } else { b };
    chosen
}

// 5. Covariant Self record literal coercion (inout)
struct SlicePair<'a> {
    left: &'a [u8],
    right: &'a [u8],
}

impl<'a> SlicePair<'a> {
    fn from_longer<'long: 'a>(left: &'long [u8], right: &'long [u8]) -> Self {
        Self { left, right }
    }
}

// 6. Same-aggregate identity cast (anyhow)
#[derive(Clone, Copy)]
struct Tag(u32);

fn identity_cast(t: Tag) -> u32 {
    let same = t as Tag;
    same.0
}

fn main() {
    let inv = accept_invariant(CovariantOverInvariant {
        inner: Invariant(PhantomData),
    });
    let _ = inv.inner;
    let h = borrow_hint("ok").unwrap();
    let sum = loop_array_refs(&[1, 2, 3, 4, 5, 6]);
    let eq = tuple_eq_refs("hi", "there");
    let br = branch_refs(false, "a", "b");
    let data = [1u8, 2, 3];
    let pair = SlicePair::from_longer(&data, &data);
    let id = identity_cast(Tag(7));

    println!(
        "{} {} {} {} {} {}",
        h,
        sum,
        eq,
        br,
        pair.left.len() + pair.right.len(),
        id
    );
}
