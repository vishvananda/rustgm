enum Value {
    Child(Node),
    Leaf,
}
struct Node {
    children: Vec<Value>,
    count: u8,
}
impl Node {
    fn next(&mut self, index: &usize) -> &mut Value {
        &mut self.children[*index]
    }
    fn key(&self) -> usize {
        self.count as usize
    }
}
fn go(mut node: &mut Node, n: u8) -> u8 {
    let mut sum = 0;
    for k in 0..n {
        let index = node.key();
        sum += 1;
        if k == n - 1 {
            *node.next(&index) = Value::Leaf;
        } else if let Value::Child(child) = node.next(&index) {
            let other = node.next(&index);
            *other = Value::Leaf;
            node = child;
        } else {
            return 0;
        }
    }
    sum
}
fn main() {
    let child = Node {
        children: vec![Value::Leaf],
        count: 0,
    };
    let mut parent = Node {
        children: vec![Value::Child(child)],
        count: 0,
    };
    assert_eq!(go(&mut parent, 2), 2);
}
