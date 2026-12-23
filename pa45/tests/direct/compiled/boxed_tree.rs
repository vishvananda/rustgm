use std::sync::atomic::{AtomicUsize, Ordering};

pub static DROPS: AtomicUsize = AtomicUsize::new(0);

pub struct Caption(pub String);
impl Drop for Caption {
    fn drop(&mut self) {
        assert_eq!(self.0, "example");
        DROPS.fetch_add(1, Ordering::Relaxed);
    }
}

pub enum Node<T> {
    Item(T),
    Branch(Box<Branch<T>>),
}

pub struct Branch<T> {
    pub child: Node<T>,
    pub label: String,
    pub caption: Option<Caption>,
}

pub struct Item<T>(pub Box<Node<T>>, pub u32);

pub fn make<T>(element: T, id: u32) -> Option<Item<T>> {
    Some(Item(
        Box::new(Node::Branch(Box::new(Branch {
            child: Node::Item(element),
            label: "first".into(),
            caption: Some(Caption("example".into())),
        }))),
        id,
    ))
}
