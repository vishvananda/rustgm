// The pointer is opaque. No operation dereferences it.
struct Shared<T>(*const T);

unsafe impl<T: Send + Sync> Send for Shared<T> {}
unsafe impl<T: Send + Sync> Sync for Shared<T> {}

struct Node0(Shared<Node1>);
struct Node1(Shared<Node2>);
struct Node2(Shared<Node3>);
struct Node3(Shared<Node4>);
struct Node4(Shared<Node5>);
struct Node5(Shared<Node6>);
struct Node6(Shared<Node7>);
struct Node7(Shared<Node8>);
struct Node8(Shared<Node9>);
struct Node9(Shared<Node10>);
struct Node10(Shared<Node11>);
struct Node11(Shared<Node12>);
struct Node12(Shared<Node13>);
struct Node13(Shared<Node14>);
struct Node14(Shared<Node15>);
struct Node15(Shared<Node16>);
struct Node16(Shared<Node17>);
struct Node17(Shared<Node18>);
struct Node18(Shared<Node0>);

trait Value {
    fn get(&self) -> u8;
}

impl Value for Node0 {
    fn get(&self) -> u8 {
        13
    }
}

trait Payload {
    fn first(&self) -> u8;
    fn second(&self) -> u8 {
        self.first() + 1
    }
    fn third(&self) -> u8;
}

impl<T: Value + Send + Sync> Payload for T {
    fn first(&self) -> u8 {
        self.get()
    }

    fn third(&self) -> u8 {
        self.get() + 2
    }
}

fn total(value: &dyn Payload) -> u8 {
    value.first() + value.second() + value.third()
}

fn main() {
    let node = Node0(Shared(0 as *const Node1));
    let _ = 1 / ((total(&node) == 42) as u8);
}
