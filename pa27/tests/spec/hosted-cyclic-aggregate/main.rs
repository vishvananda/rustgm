#[repr(C)]
struct Words {
    flag: u8,
    code: u32,
}

#[repr(C)]
struct Checked {
    flag: bool,
    code: char,
}

#[repr(C)]
struct Node {
    words: Words,
    view: &'static Checked,
}

static NODE: Node = Node {
    words: Words {
        flag: if cfg!(invalid_flag) { 2 } else { 1 },
        code: if cfg!(invalid_code) { 0xd800 } else { 0x1f33f },
    },
    // The same address names a compound view while NODE is initializing.
    // Reading only initialized fields is valid despite the internal padding.
    view: unsafe { &*(&raw const NODE.words).cast::<Checked>() },
};

// Force a typed field read for pinned Rust's independent invalid cases.
#[cfg(invalid_flag)]
const _: bool = NODE.view.flag;
#[cfg(invalid_code)]
const _: char = NODE.view.code;

const FLAGS: (bool, u32) = (NODE.view.flag, NODE.view.code as u32);

fn main() {
    let other = std::hint::black_box(NODE.view);
    let same = core::ptr::eq(other as *const Checked as *const Words, &NODE.words);
    println!(
        "{} {} {} {} {}",
        FLAGS.0, FLAGS.1, other.flag, other.code as u32, same
    );
}
