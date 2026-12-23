struct Link<T>(*const T);
unsafe impl<T: Send> Send for Link<T> {}
trait Gate {}
impl<T: Send> Gate for T {}
struct Checked<T>(*const T);
unsafe impl<T: Gate> Send for Checked<T> {}
struct Root(Checked<Node>, Link<Node>);
struct Node(Link<Root>);
struct Required<T: Send>(T);
fn read(_: Required<Root>) {}
fn main() {}
