struct Link<T>(*const T);
unsafe impl<T: Send> Send for Link<T> {}
trait Gate {}
impl<T: Send> Gate for T {}
struct Checked<T>(*const T);
unsafe impl<T: Gate> Send for Checked<T> {}
fn require<T: Send>() {}
struct Root<T>(Checked<Node<T>>, Link<Node<T>>);
struct Node<T>(Link<Root<T>>, T);
fn prove<T: Send>() {
    require::<Root<T>>();
}
fn main() {
    prove::<u16>();
}
