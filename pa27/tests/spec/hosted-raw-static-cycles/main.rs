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

fn main() {
    assert!(std::ptr::eq(&SELF, SELF.next));
    assert!(std::ptr::eq(&LEFT, LEFT.next.next));
    assert!(std::ptr::eq(&RIGHT, RIGHT.next.next));
    println!("{} {} {}", SELF.next.tag, LEFT.next.tag, RIGHT.next.tag);
}
