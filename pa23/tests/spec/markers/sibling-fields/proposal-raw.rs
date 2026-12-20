// The pointers are only tags. Neither wrapper ever dereferences one.
struct Left<T>(*const T);
struct Right<T>(*const T);

unsafe impl<T: Send> Send for Left<T> {}
unsafe impl<T: Send> Send for Right<T> {}

struct Node0(Left<Node20>, *const u8);
struct Node1(Left<Node0>, Right<Node0>);
struct Node2(Left<Node1>, Right<Node1>);
struct Node3(Left<Node2>, Right<Node2>);
struct Node4(Left<Node3>, Right<Node3>);
struct Node5(Left<Node4>, Right<Node4>);
struct Node6(Left<Node5>, Right<Node5>);
struct Node7(Left<Node6>, Right<Node6>);
struct Node8(Left<Node7>, Right<Node7>);
struct Node9(Left<Node8>, Right<Node8>);
struct Node10(Left<Node9>, Right<Node9>);
struct Node11(Left<Node10>, Right<Node10>);
struct Node12(Left<Node11>, Right<Node11>);
struct Node13(Left<Node12>, Right<Node12>);
struct Node14(Left<Node13>, Right<Node13>);
struct Node15(Left<Node14>, Right<Node14>);
struct Node16(Left<Node15>, Right<Node15>);
struct Node17(Left<Node16>, Right<Node16>);
struct Node18(Left<Node17>, Right<Node17>);
struct Node19(Left<Node18>, Right<Node18>);
struct Node20(Left<Node19>, Right<Node19>);

trait Proposal: Send {}
impl Proposal for Node20 {}
fn transfer<T: Proposal>(value: T) -> T {
    value
}

fn main() {
    let node = Node20(Left(0 as *const Node19), Right(0 as *const Node19));
    let back = transfer(node);
    let _ = 1 / ((back.0.0 as usize == 0 && back.1.0 as usize == 0) as u32);
}
