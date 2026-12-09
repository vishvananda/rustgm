struct Node {
    next: &'static Node,
    tag: u32,
}

static SELF: Node = Node {
    next: unsafe { &*(&raw const SELF) },
    tag: 7,
};

static LEFT: Node = Node {
    next: unsafe { &*(&raw const RIGHT) },
    tag: 11,
};

static RIGHT: Node = Node {
    next: unsafe { &*(&raw const LEFT) },
    tag: 13,
};

struct Fields {
    local: &'static u32,
    remote: &'static u32,
    rows: [(u32, u32); 2],
}

static FIELD_LEFT: Fields = Fields {
    local: unsafe { &*(&raw const FIELD_LEFT.rows[1].0) },
    remote: unsafe { &*(&raw const FIELD_RIGHT.rows[0].1) },
    rows: [(17, 19), (23, 29)],
};

static FIELD_RIGHT: Fields = Fields {
    local: unsafe { &*(&raw const FIELD_RIGHT.rows[1].1) },
    remote: unsafe { &*(&raw const FIELD_LEFT.rows[0].0) },
    rows: [(31, 37), (41, 43)],
};

struct Windows {
    own: &'static [u32],
    peer: &'static [u32],
    data: [u32; 4],
}

static WINDOW_LEFT: Windows = Windows {
    own: unsafe {
        &*std::ptr::slice_from_raw_parts((&raw const WINDOW_LEFT.data).cast::<u32>().add(1), 2)
    },
    peer: unsafe {
        &*std::ptr::slice_from_raw_parts((&raw const WINDOW_RIGHT.data).cast::<u32>(), 3)
    },
    data: [47, 53, 59, 61],
};

static WINDOW_RIGHT: Windows = Windows {
    own: unsafe {
        &*std::ptr::slice_from_raw_parts((&raw const WINDOW_RIGHT.data).cast::<u32>().add(2), 2)
    },
    peer: unsafe {
        &*std::ptr::slice_from_raw_parts((&raw const WINDOW_LEFT.data).cast::<u32>().add(1), 1)
    },
    data: [67, 71, 73, 79],
};

struct Word {
    signed: &'static i32,
    high: &'static u8,
    value: u32,
}

static WORD_LEFT: Word = Word {
    signed: unsafe { &*(&raw const WORD_LEFT.value).cast::<i32>() },
    high: unsafe { &*(&raw const WORD_RIGHT.value).cast::<u8>().add(2) },
    value: 0x8001_0203,
};

static WORD_RIGHT: Word = Word {
    signed: unsafe { &*(&raw const WORD_RIGHT.value).cast::<i32>() },
    high: unsafe { &*(&raw const WORD_LEFT.value).cast::<u8>().add(2) },
    value: 0x1234_5678,
};

fn main() {
    assert!(std::ptr::eq(&SELF, SELF.next));
    assert!(std::ptr::eq(&LEFT, LEFT.next.next));
    assert!(std::ptr::eq(&RIGHT, RIGHT.next.next));
    println!("{} {} {}", SELF.next.tag, LEFT.next.tag, RIGHT.next.tag);
    assert!(std::ptr::eq(FIELD_LEFT.local, &FIELD_LEFT.rows[1].0));
    assert!(std::ptr::eq(FIELD_LEFT.remote, &FIELD_RIGHT.rows[0].1));
    assert!(std::ptr::eq(FIELD_RIGHT.local, &FIELD_RIGHT.rows[1].1));
    assert!(std::ptr::eq(FIELD_RIGHT.remote, &FIELD_LEFT.rows[0].0));
    println!(
        "{} {} {} {}",
        FIELD_LEFT.local, FIELD_LEFT.remote, FIELD_RIGHT.local, FIELD_RIGHT.remote
    );
    assert!(std::ptr::eq(WINDOW_LEFT.own, &WINDOW_LEFT.data[1..3]));
    assert!(std::ptr::eq(WINDOW_RIGHT.own, &WINDOW_RIGHT.data[2..]));
    assert!(std::ptr::eq(WINDOW_LEFT.peer, &WINDOW_RIGHT.data[..3]));
    assert!(std::ptr::eq(WINDOW_RIGHT.peer, &WINDOW_LEFT.data[1..2]));
    println!(
        "{} {} {} {}",
        WINDOW_LEFT.own[0], WINDOW_RIGHT.own[1], WINDOW_LEFT.peer[1], WINDOW_RIGHT.peer[0]
    );
    assert_eq!(
        std::ptr::from_ref(WORD_LEFT.signed).cast::<u32>(),
        &raw const WORD_LEFT.value
    );
    assert_eq!(
        std::ptr::from_ref(WORD_RIGHT.signed).cast::<u32>(),
        &raw const WORD_RIGHT.value
    );
    assert_eq!(*WORD_LEFT.signed as u32, WORD_LEFT.value);
    assert_eq!(*WORD_RIGHT.signed as u32, WORD_RIGHT.value);
    assert_eq!((*WORD_LEFT.high, *WORD_RIGHT.high), (0x34, 1));
    println!("{} {}", WORD_LEFT.high, WORD_RIGHT.high);
}
