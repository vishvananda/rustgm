#[repr(C)]
struct Words {
    target: *const u8,
    witness: u64,
}

unsafe impl Sync for Words {}

#[repr(C)]
struct Reading {
    target: &'static bool,
    witness: u64,
}

#[repr(C)]
struct Node {
    marker: u8,
    words: Words,
    view: &'static Reading,
}

static NODE: Node = Node {
    marker: 19,
    words: Words {
        target: &raw const STORAGE.flag,
        witness: 71,
    },
    view: unsafe { &*(&raw const NODE.words).cast::<Reading>() },
};

#[repr(C)]
struct Storage {
    prefix: u64,
    flag: u8,
}

static STORAGE: Storage = Storage {
    prefix: 313,
    flag: 1,
};

fn main() {
    println!("{} {} {} {}", *NODE.view.target, NODE.view.witness, NODE.marker, STORAGE.prefix);
}
