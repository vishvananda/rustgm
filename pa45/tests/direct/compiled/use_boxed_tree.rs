use boxed_tree::*;
use std::sync::atomic::Ordering;

trait Source {
    fn item(&self, id: u32) -> Option<Item<u8>>;
}
struct First;
impl Source for First {
    fn item(&self, id: u32) -> Option<Item<u8>> {
        make(4, id)
    }
}

fn get(source: &dyn Source, id: u32) -> Option<u32> {
    source.item(id).filter(|it| it.1 > 0).map(|it| it.1)
}

fn main() {
    assert_eq!(get(&First, 17), Some(17));
    assert_eq!(DROPS.load(Ordering::Relaxed), 1);
    assert_eq!(get(&First, 0), None);
    assert_eq!(DROPS.load(Ordering::Relaxed), 2);
}
