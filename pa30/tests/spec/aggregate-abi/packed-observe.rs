#[repr(C, packed)]
pub struct Word {
    value: u32,
}

#[repr(C)]
pub struct Misplaced {
    tag: u8,
    word: Word,
}

#[repr(C, packed)]
pub struct Pair {
    tag: u8,
    value: u64,
}

#[repr(C, packed(2))]
pub struct Narrow {
    tag: u16,
    value: u32,
}

#[repr(C)]
pub struct Recovered {
    prefix: u16,
    inner: Narrow,
}

unsafe extern "C" {
    safe fn host_word(value: Word, delta: u32) -> Word;
    safe fn host_misplaced(value: Misplaced, delta: u32) -> Misplaced;
    safe fn host_pair(value: Pair, delta: u64) -> Pair;
    safe fn host_narrow(value: Narrow, delta: u32) -> Narrow;
    safe fn host_recovered(value: Recovered, delta: u32) -> Recovered;
    safe fn check_exports();
    safe fn print_values(
        word: u32,
        tag: u8,
        misplaced: u32,
        pair_tag: u8,
        pair: u64,
        narrow_tag: u16,
        narrow: u32,
        prefix: u16,
        recovered_tag: u16,
        recovered: u32,
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_word(mut value: Word, delta: u32) -> Word {
    value.value += delta;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_misplaced(mut value: Misplaced, delta: u32) -> Misplaced {
    value.tag += 1;
    value.word.value += delta;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_pair(mut value: Pair, delta: u64) -> Pair {
    value.tag += 1;
    value.value += delta;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_narrow(mut value: Narrow, delta: u32) -> Narrow {
    value.tag += 1;
    value.value += delta;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_recovered(mut value: Recovered, delta: u32) -> Recovered {
    value.prefix += 1;
    value.inner.tag += 1;
    value.inner.value += delta;
    value
}

fn main() {
    let word = host_word(Word { value: 11 }, 3);
    let misplaced = host_misplaced(
        Misplaced {
            tag: 2,
            word: Word { value: 20 },
        },
        5,
    );
    let pair = host_pair(
        Pair {
            tag: 3,
            value: 0x1_0000_0001,
        },
        9,
    );
    let narrow = host_narrow(
        Narrow {
            tag: 200,
            value: 30,
        },
        7,
    );
    let recovered = host_recovered(
        Recovered {
            prefix: 300,
            inner: Narrow {
                tag: 400,
                value: 40,
            },
        },
        11,
    );
    print_values(
        word.value,
        misplaced.tag,
        misplaced.word.value,
        pair.tag,
        pair.value,
        narrow.tag,
        narrow.value,
        recovered.prefix,
        recovered.inner.tag,
        recovered.inner.value,
    );
    check_exports();
}
