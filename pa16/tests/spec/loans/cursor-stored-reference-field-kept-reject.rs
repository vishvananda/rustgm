struct Node<'a> {
    value: u8,
    next: Link<'a>,
}
enum Link<'a> {
    More(&'a mut Node<'a>),
    End,
}
enum Kept<'a> {
    Held(&'a mut u8),
    Empty,
}
fn bump(mut cur: &mut Node<'_>) {
    let mut kept = Kept::Empty;
    loop {
        cur = match &mut cur.next {
            Link::More(next) => {
                if let Kept::Held(old) = kept {
                    *old += 1;
                }
                kept = Kept::Held(&mut next.value);
                &mut **next
            }
            Link::End => return,
        };
    }
}
fn main() {
    let mut last = Node { value: 1, next: Link::End };
    let mut first = Node { value: 0, next: Link::More(&mut last) };
    bump(&mut first);
}
