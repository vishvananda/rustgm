struct Node<'a> {
    item: &'a mut Cell<'a>,
    step: u8,
}
enum Cell<'a> {
    Child(Node<'a>),
    Leaf,
}
impl<'a> Node<'a> {
    fn get(&mut self, _key: &u8) -> &mut Cell<'a> {
        self.item
    }
    fn key(&self) -> u8 {
        self.step
    }
}
fn walk(mut node: &mut Node, n: u8) -> u8 {
    let mut k = 0;
    let mut sum = 0;
    while k < n {
        let key = node.key();
        sum += key;
        if k % 2 == 0 {
            if let Cell::Child(child) = node.get(&key) {
                node = child
            } else {
                return 0;
            }
        } else if k == n - 1 {
            *node.get(&key) = Cell::Leaf;
        } else if let Cell::Child(child) = node.get(&key) {
            node = child;
        } else {
            return 0;
        }
        k += 1;
    }
    sum
}
fn main() {
    let mut leaf = Cell::Leaf;
    let child = Node {
        item: &mut leaf,
        step: 2,
    };
    let mut slot = Cell::Child(child);
    let grandchild = Node {
        item: &mut slot,
        step: 3,
    };
    let mut next = Cell::Child(grandchild);
    let parent = Node {
        item: &mut next,
        step: 4,
    };
    let mut first = Cell::Child(parent);
    let mut root = Node {
        item: &mut first,
        step: 1,
    };
    let _ = 1 / ((walk(&mut root, 4) == 10) as u8);
}
