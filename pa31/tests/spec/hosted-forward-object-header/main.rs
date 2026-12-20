impl AsRef<dyn Read> for Box<dyn Data> {
    fn as_ref(&self) -> &(dyn Read + 'static) {
        &Number(22)
    }
}
trait Read: Send + Sync + 'static {
    fn value(&self) -> u8;
}
trait Data: Read + Send + Sync + 'static {
    fn base(&self) -> &dyn Read;
}
struct Number(u8);
impl Read for Number {
    fn value(&self) -> u8 {
        self.0
    }
}
impl Data for Number {
    fn base(&self) -> &dyn Read {
        self
    }
}
struct Row {
    op: Box<dyn Data>,
}
fn read(node: &Row) -> u8 {
    #[cfg(ambiguous)]
    {
        let unknown = node.op.as_ref();
        let _ = unknown.value();
    }
    #[cfg(other)]
    let _invalid: &dyn Send = node.op.as_ref() as &dyn Send;
    let base: &dyn Read = node.op.as_ref() as &dyn Read;
    base.value()
}
fn main() {
    println!(
        "{}",
        read(&Row {
            op: Box::new(Number(7))
        })
    );
}
