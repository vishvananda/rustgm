struct Node<'a> {
    value: u8,
    next: Link<'a>,
}
enum Link<'a> {
    More(&'a mut Node<'a>),
    End,
}
enum Kept<'k, 'n> {
    Held(&'k mut Node<'n>),
    Empty,
}
fn hold(cur: &mut Node<'_>) {
    let mut kept = Kept::Empty;
    loop {
        let node = match &mut cur.next {
            Link::More(next) => &mut **next,
            Link::End => break,
        };
        if let Kept::Held(old) = kept {
            old.value += 1;
        }
        kept = Kept::Held(node);
    }
}
fn main() {
    let mut last = Node { value: 1, next: Link::End };
    let mut first = Node { value: 0, next: Link::More(&mut last) };
    hold(&mut first);
}
