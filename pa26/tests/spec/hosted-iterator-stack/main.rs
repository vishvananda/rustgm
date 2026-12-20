enum Kind<T> {
    Leaf(Vec<T>),
    Group(Vec<Tree<T>>),
}
struct Tree<T> {
    kind: Kind<T>,
}
impl<T> Tree<T> {
    fn leaves(&self) -> impl Iterator<Item = &[T]> {
        let mut cursor = std::slice::from_ref(self).iter();
        let mut stack = Vec::new();
        std::iter::from_fn(move || {
            loop {
                match cursor.next().map(|node| &node.kind) {
                    Some(Kind::Leaf(values)) => return Some(values.as_slice()),
                    Some(Kind::Group(children)) => {
                        stack.push(std::mem::replace(&mut cursor, children.iter()));
                    }
                    None => cursor = stack.pop()?,
                }
            }
        })
    }
}
fn main() {
    let leaf = Tree {
        kind: Kind::Leaf(vec![3u32, 7]),
    };
    let tree = Tree {
        kind: Kind::Group(vec![
            leaf,
            Tree {
                kind: Kind::Leaf(vec![]),
            },
        ]),
    };
    let mut iter = tree.leaves();
    assert_eq!(iter.next().unwrap(), &[3, 7]);
    assert!(iter.next().unwrap().is_empty());
    assert!(iter.next().is_none());
}
