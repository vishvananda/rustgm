// A reference read from a union field views its target's storage at the
// field's own type, so fields of a wrapper read the bytes of the scalar or
// array the reference was stored as.
#[repr(transparent)]
struct Wrapper(u32);

#[repr(C)]
struct Pair {
    first: u16,
    second: u16,
}

union Shared<'a> {
    number: &'a u32,
    wrapper: &'a Wrapper,
}

union Halves<'a> {
    array: &'a [u16; 2],
    pair: &'a Pair,
}

union Exclusive<'a> {
    number: &'a mut u32,
    wrapper: &'a mut Wrapper,
}

const fn wrap(number: &u32) -> &Wrapper {
    unsafe { Shared { number }.wrapper }
}

const fn bump() -> u32 {
    let mut number = 5;
    let wrapper = unsafe { Exclusive { number: &mut number }.wrapper };
    wrapper.0 += 1;
    number
}

const SEVEN: u32 = wrap(&7).0;
const PAIR: &Pair = unsafe { Halves { array: &[3, 4] }.pair };
const SUM: u16 = PAIR.first + PAIR.second;
const SIX: u32 = bump();

fn main() {
    check(SEVEN == 7);
    check(SUM == 7 && PAIR.second == 4);
    check(SIX == 6);
    check(wrap(&9).0 == 9);
}
