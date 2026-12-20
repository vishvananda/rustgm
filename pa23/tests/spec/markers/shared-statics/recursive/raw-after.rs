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
struct Node9(Shared<Node10>, *const u8);
struct Node10(Shared<Node11>);
struct Node11(Shared<Node12>);
struct Node12(Shared<Node13>);
struct Node13(Shared<Node14>);
struct Node14(Shared<Node15>);
struct Node15(Shared<Node16>);
struct Node16(Shared<Node17>);
struct Node17(Shared<Node18>);
struct Node18(Shared<Node0>);

static ROOT: Node0 = Node0(Shared(0 as *const Node1));

fn main() {
    let _ = 1 / ((ROOT.0.0 as usize == 0) as u32);
}
