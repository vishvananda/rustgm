use std::cell::Cell;

// Preserves outer #[repr(align(16))] backing when projecting a constant borrow
// &ALIGNED_TAGS.tags (hashbrown SSE2 empty-table alignment).
#[repr(C, align(16))]
struct AlignedTags {
    _align: [u128; 0],
    tags: [u8; 16],
}

const EMPTY_TAGS: AlignedTags = AlignedTags {
    _align: [],
    tags: [0x80; 16],
};

const EMPTY_TAG_REF: &[u8; 16] = &EMPTY_TAGS.tags;
const EMPTY_TAG_PTR: *const u8 = EMPTY_TAGS.tags.as_ptr();

const fn make_tag(x: u8) -> u8 {
    x.wrapping_mul(3).wrapping_add(1)
}

// Inline const block promotion of slice containing const-fn results (icu_collections).
fn promoted_inline_slice() -> &'static [u8] {
    const { &[make_tag(1), make_tag(2), make_tag(3)] }
}

// Retained constant storage behind &'static Holder<T> (icu_properties).
struct Holder<T> {
    value: T,
}

const fn make_holder<T>(value: T) -> Holder<T> {
    Holder { value }
}

fn static_holder() -> &'static Holder<u32> {
    const { &make_holder::<u32>(42) }
}

struct Node<S> {
    _val: S,
}

struct HiddenPtr<S> {
    _ptr: *mut Node<S>,
    _owned: Option<Box<Node<S>>>,
}

#[cfg(const_hidden_drop)]
const fn bad_const_drop<S>(x: HiddenPtr<S>) -> usize {
    let _ = x;
    0
}

const fn ok_const_copy(x: [u8; 4]) -> u8 {
    x[0] + x[3]
}

fn main() {
    let ref_addr = EMPTY_TAG_REF.as_ptr() as usize;
    let ptr_addr = EMPTY_TAG_PTR as usize;
    assert_eq!(ref_addr % 16, 0);
    assert_eq!(ptr_addr % 16, 0);
    assert_eq!(EMPTY_TAG_REF[0], 0x80);
    assert_eq!(EMPTY_TAG_REF[15], 0x80);

    let local_ref: &[u8; 16] = &EMPTY_TAGS.tags;
    assert_eq!((local_ref.as_ptr() as usize) % 16, 0);

    let slice = promoted_inline_slice();
    let holder = static_holder();
    let c = Cell::new(ok_const_copy([2, 0, 0, 5]));
    let hidden: HiddenPtr<u32> = HiddenPtr {
        _ptr: std::ptr::null_mut(),
        _owned: None,
    };
    drop(hidden);

    println!(
        "{} {} {} {:?} {} {}",
        ref_addr % 16,
        ptr_addr % 16,
        EMPTY_TAG_REF[0],
        slice,
        holder.value,
        c.get()
    );
}
