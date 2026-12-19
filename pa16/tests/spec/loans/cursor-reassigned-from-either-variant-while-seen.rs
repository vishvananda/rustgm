struct Pair<'a> {
    left: Node<'a>,
    right: u8,
}

enum Node<'a> {
    Pair(&'a mut Pair<'a>),
    Swap(&'a mut Pair<'a>),
    End(u8),
}

fn walk(head: &mut Node<'_>) {
    let mut cursor = head;
    loop {
        let seen = &*cursor;
        cursor = match cursor {
            Node::Pair(pair) => &mut pair.left,
            Node::Swap(pair) => &mut pair.left,
            Node::End(_) => break,
        };
        let _ = seen;
    }
}

fn main() {
    let mut inner = Pair { left: Node::End(1), right: 2 };
    let mut head = Node::Swap(&mut inner);
    walk(&mut head);
}
