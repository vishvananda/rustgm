use std::cell::Cell;
use std::rc::Rc;

struct Count(Rc<Cell<usize>>);

impl Drop for Count {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

enum Node<T> {
    Leaf(T),
    Branch(Box<Node<T>>),
}

struct Job<T> {
    root: Box<(u8, Node<T>)>,
    code: u32,
}

fn finish(job: Job<Count>) -> u32 {
    job.code
}

fn start<T>(value: T) -> Job<T> {
    Job {
        root: Box::new((1, Node::Branch(Box::new(Node::Leaf(value))))),
        code: 42,
    }
}

fn main() {
    let drops = Rc::new(Cell::new(0));
    assert_eq!(finish(start(Count(drops.clone()))), 42);
    assert_eq!(drops.get(), 1);
}
