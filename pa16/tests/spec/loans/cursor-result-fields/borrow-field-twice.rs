struct Node {
    value: Entry,
}
enum Entry {
    Value(u8),
    Empty,
}
impl Node {
    fn item(&mut self) -> &mut Entry {
        &mut self.value
    }
}
fn read(node: &mut Node) -> u8 {
    if let Entry::Value(value) = node.item() {
        let x = node.item();
        *x = Entry::Empty;
        *value
    } else {
        0
    }
}
fn main() {
    let mut node = Node {
        value: Entry::Value(1),
    };
    let _ = 1 / ((read(&mut node) == 2) as u8);
}
