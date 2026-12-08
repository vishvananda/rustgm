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
}
