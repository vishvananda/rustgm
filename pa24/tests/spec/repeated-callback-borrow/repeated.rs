struct Context<'a>(&'a u8);
struct Node<T>(T);
trait Read {
    fn value(&self) -> u8;
}
impl Read for u8 {
    fn value(&self) -> u8 {
        *self
    }
}
fn eval<T: Read>(ctx: &Context<'_>, node: &Node<T>) -> u8 {
    *ctx.0 + node.0.value()
}
fn using<T, F>(node: &Node<T>, mut callback: F) -> u8
where
    F: for<'a, 'b> FnMut(&'a Context<'a>, &'b Node<T>) -> u8,
{
    callback(&Context(&7), node)
}
fn call<T: Read>(node: &Node<T>) -> u8 {
    using(node, self::eval)
}
fn main() {
    if call(&Node(3u8)) != 10 {
        loop {}
    }
}
