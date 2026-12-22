// These wrappers never dereference their pointers.
struct Link<T>(*const T);
unsafe impl<T: Send> Send for Link<T> {}

trait Gate {}
impl<T: Send> Gate for T {}

struct Checked<T>(*const T);
unsafe impl<T: Gate> Send for Checked<T> {}

struct Root(*mut u8, Checked<Node>, Link<Node>);
struct Node(Link<Root>);

fn require<T: Send>() {}
fn main() {
    require::<Root>();
}
