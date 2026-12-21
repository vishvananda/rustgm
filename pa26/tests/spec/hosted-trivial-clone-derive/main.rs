use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Wide([u64; 16]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tagged {
    Empty,
    Small(u32),
    Large([u64; 8]),
}

#[derive(Clone, Copy)]
#[repr(packed)]
struct Packed {
    tag: u8,
    value: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Borrowed<'a>(&'a u64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Fixed<const N: usize>([u64; N]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Generic<T>(T);

#[derive(Clone, PartialEq, Eq, Debug)]
struct Owned {
    label: String,
    items: Vec<u64>,
}

static CUSTOM_CLONES: AtomicUsize = AtomicUsize::new(0);

#[derive(Copy, PartialEq, Eq, Debug)]
struct ManualCopy(u64);

impl Clone for ManualCopy {
    fn clone(&self) -> Self {
        CUSTOM_CLONES.fetch_add(1, Ordering::Relaxed);
        Self(self.0)
    }
}

fn main() {
    let wides = [Wide([1; 16]), Wide([2; 16]), Wide([3; 16])];
    let cloned_wides = wides.to_vec();
    assert_eq!(cloned_wides.as_slice(), &wides);
    let mut dst_wides = vec![Wide([0; 16]); 3];
    dst_wides.clone_from_slice(&wides);
    assert_eq!(dst_wides, cloned_wides);
    assert_eq!(cloned_wides.clone(), dst_wides);

    let tags = [Tagged::Empty, Tagged::Small(7), Tagged::Large([9; 8])];
    assert_eq!(tags.to_vec().as_slice(), &tags);

    let packed = [
        Packed { tag: 1, value: 11 },
        Packed { tag: 2, value: 22 },
    ];
    let packed_vec = packed.to_vec();
    assert_eq!(packed_vec.len(), 2);
    let (t0, v0) = (packed_vec[0].tag, packed_vec[0].value);
    let (t1, v1) = (packed_vec[1].tag, packed_vec[1].value);
    assert_eq!((t0, v0, t1, v1), (1, 11, 2, 22));

    let anchor = 42u64;
    let refs = [Borrowed(&anchor), Borrowed(&anchor)];
    assert_eq!(refs.to_vec().as_slice(), &refs);

    let fixed = [Fixed([1, 2, 3, 4]), Fixed([5, 6, 7, 8])];
    assert_eq!(fixed.to_vec().as_slice(), &fixed);

    let generic = [Generic(10u64), Generic(20u64)];
    assert_eq!(generic.to_vec().as_slice(), &generic);

    let owned = [
        Owned {
            label: String::from("a"),
            items: vec![1, 2],
        },
        Owned {
            label: String::from("b"),
            items: vec![3, 4],
        },
    ];
    assert_eq!(owned.to_vec().as_slice(), &owned);

    // Deriving Copy alone must preserve the manual Clone implementation.
    let manual = [ManualCopy(1), ManualCopy(2), ManualCopy(3)];
    let before = CUSTOM_CLONES.load(Ordering::Relaxed);
    let manual_vec = manual.to_vec();
    assert_eq!(manual_vec.as_slice(), &manual);
    assert_eq!(CUSTOM_CLONES.load(Ordering::Relaxed) - before, 3);

    // Deriving Clone on a type parameter clones the field even when this
    // particular instantiation happens to be Copy.
    let wrapped = [Generic(ManualCopy(4)), Generic(ManualCopy(5))];
    let before = CUSTOM_CLONES.load(Ordering::Relaxed);
    let copies = wrapped.to_vec();
    assert_eq!(copies.as_slice(), &wrapped);
    assert_eq!(CUSTOM_CLONES.load(Ordering::Relaxed) - before, 2);
}
