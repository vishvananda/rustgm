#[repr(C)]
struct Words {
    target: *const u8,
    witness: u64,
}

// The only value stored in this fixture points into an immutable static.
unsafe impl Sync for Words {}

#[repr(C)]
struct Reading {
    target: &'static bool,
    witness: u64,
}

#[repr(C)]
struct Node {
    flag: u8,
    marker: u8,
    words: Words,
    view: &'static Reading,
}

#[cfg(invalid_target)]
const FLAG: u8 = 2;
#[cfg(not(invalid_target))]
const FLAG: u8 = 1;

static NODE: Node = Node {
    flag: FLAG,
    marker: 19,
    words: Words {
        target: &raw const NODE.flag,
        witness: 71,
    },
    view: unsafe { &*(&raw const NODE.words).cast::<Reading>() },
};

fn main() {
    println!(
        "{} {} {}",
        *NODE.view.target, NODE.view.witness, NODE.marker
    );
}
