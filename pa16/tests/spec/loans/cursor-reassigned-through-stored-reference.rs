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
        cur.value += 1;
        cur = match &mut cur.next {
            Link::More(next) => &mut **next,
            Link::End => return,
        };
    }
}
fn last(mut cur: &mut Node<'_>) -> u8 {
    while let Link::More(next) = &mut cur.next {
        cur = &mut **next;
    }
    cur.value
}
fn bump_twice(mut cur: &mut Node<'_>) {
    loop {
        let node = match &mut cur.next {
            Link::More(next) => {
                next.value += 1;
                &mut **next
            }
            Link::End => return,
        };
        node.value += 1;
        cur = node;
    }
}
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
fn main() {
    let mut third = Node { value: 2, next: Link::End };
    let mut second = Node { value: 1, next: Link::More(&mut third) };
    let mut first = Node { value: 0, next: Link::More(&mut second) };
    bump(&mut first);
    bump_twice(&mut first);
    check(last(&mut first) == 5);
    check(first.value == 1);
}
