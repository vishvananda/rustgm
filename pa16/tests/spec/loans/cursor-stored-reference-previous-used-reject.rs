struct Node<'a> {
    value: u8,
    next: Link<'a>,
}
enum Link<'a> {
    More(&'a mut Node<'a>),
    End,
}
fn touch(node: &mut Node<'_>) { node.value += 1; }
fn bump(mut cur: &mut Node<'_>) {
    loop {
        let previous = &mut *cur;
        cur = match &mut previous.next {
            Link::More(next) => &mut **next,
            Link::End => return,
        };
        touch(previous);
    }
}
fn main() {
    let mut last = Node { value: 1, next: Link::End };
    let mut first = Node { value: 0, next: Link::More(&mut last) };
    bump(&mut first);
}
