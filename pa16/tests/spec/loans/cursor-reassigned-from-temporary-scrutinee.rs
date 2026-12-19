struct Node<'a> {
    value: u8,
    next: Link<'a>,
}

enum Link<'a> {
    More(&'a mut Node<'a>),
    End,
}

// Each visit borrows the next link into a fresh temporary. A reborrow
// through the previous visit's temporary does not overlap the new one.
fn bump(mut cur: &mut Node<'_>) {
    loop {
        cur.value += 1;
        match &mut cur.next {
            Link::More(next) => cur = &mut **next,
            Link::End => return,
        }
    }
}

fn main() {
    let mut last = Node { value: 1, next: Link::End };
    let mut first = Node { value: 0, next: Link::More(&mut last) };
    bump(&mut first);
}
