struct Pair<'a> {
    left: Node<'a>,
    right: u8,
}

enum Node<'a> {
    Pair(&'a mut Pair<'a>),
    End(u8),
}

fn walk(head: &mut Node<'_>) -> u8 {
    let mut cursor = head;
    loop {
        let pair = match cursor {
            Node::Pair(pair) => pair,
            Node::End(_) => break,
        };
        let next = &mut **pair;
        cursor = &mut next.left;
    }
    match cursor {
        Node::End(last) => *last,
        Node::Pair(pair) => pair.right,
    }
}

fn main() {
    let mut inner = Pair { left: Node::End(1), right: 2 };
    let mut head = Node::Pair(&mut inner);
    let _ = walk(&mut head);
}
