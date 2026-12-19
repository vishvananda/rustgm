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
    let mut cursor = &mut *head;
    loop {
        cursor = match cursor {
            Node::Pair(pair) => &mut pair.left,
            Node::Swap(pair) => &mut pair.left,
            Node::End(_) => break,
        };
    }
    let first = &*head;
    if let Node::End(last) = cursor {
        *last = 1;
    }
    let _ = first;
}

fn main() {
    let mut inner = Pair { left: Node::End(1), right: 2 };
    let mut head = Node::Swap(&mut inner);
    walk(&mut head);
}
