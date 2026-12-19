struct Pair<'a> {
    left: Node<'a>,
    right: u8,
}

enum Node<'a> {
    Pair(&'a mut Pair<'a>),
    Swap(&'a mut Pair<'a>),
    End(u8),
}

fn set_last(head: &mut Node<'_>, value: u8) -> u8 {
    let mut cursor = head;
    loop {
        cursor = match cursor {
            Node::Pair(pair) => &mut pair.left,
            Node::Swap(pair) => &mut pair.left,
            Node::End(_) => break,
        };
    }
    if let Node::End(last) = cursor {
        *last = value;
    }
    match cursor {
        Node::End(last) => *last,
        Node::Pair(pair) | Node::Swap(pair) => pair.right,
    }
}

fn main() {
    let mut inner = Pair { left: Node::End(1), right: 2 };
    let mut middle = Pair { left: Node::Swap(&mut inner), right: 3 };
    let mut outer = Pair { left: Node::Pair(&mut middle), right: 4 };
    let mut head = Node::Swap(&mut outer);
    let _ = set_last(&mut head, 5);
}
