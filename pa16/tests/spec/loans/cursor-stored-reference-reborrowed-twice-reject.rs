struct Node<'a> {
    value: u8,
    next: Link<'a>,
}
enum Link<'a> {
    More(&'a mut Node<'a>),
    End,
}
fn bump(mut cur: &mut Node<'_>) {
    loop {
        cur = match &mut cur.next {
            Link::More(next) => {
                let node = &mut **next;
                let again = &mut **next;
                again.value += 1;
                node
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
