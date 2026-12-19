struct Node<'a> {
    value: u8,
    next: Link<'a>,
}
enum Link<'a> {
    More(&'a mut Node<'a>),
    End,
}
enum Slot<'s, 'n> {
    Held(&'s mut &'n mut Node<'n>),
    Empty,
}
fn bump<'n>(mut cur: &'n mut Node<'n>) {
    let mut slot = Slot::Empty;
    loop {
        cur = match &mut cur.next {
            Link::More(next) => {
                let node = &mut **next;
                slot = Slot::Held(next);
                node
            }
            Link::End => break,
        };
    }
    if let Slot::Held(next) = slot {
        next.value += 1;
    }
}
fn main() {
    let mut last = Node { value: 1, next: Link::End };
    let mut first = Node { value: 0, next: Link::More(&mut last) };
    bump(&mut first);
}
