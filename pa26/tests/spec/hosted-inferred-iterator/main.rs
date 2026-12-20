use std::sync::Arc;
#[derive(Clone)]
struct Value(u32);
struct Group {
    entries: Vec<Value>,
}
fn take<T, F>(source: T, make: F) -> u32
where
    T: Send + Sync + 'static,
    F: for<'a> Fn(&'a T) -> Box<dyn Iterator<Item = Value> + Send + Sync + 'a>
        + Send
        + Sync
        + 'static,
{
    let mut iter = make(&source);
    iter.next().unwrap().0 + iter.next().unwrap().0
}
fn sum(group: &Arc<Group>) -> u32 {
    take(group.clone(), |this| {
        #[cfg(not(wrong))]
        let it = this.entries.iter().cloned();
        #[cfg(wrong)]
        let it = this.entries.iter().map(|v| v.0);
        Box::new(it) as Box<dyn Iterator<Item = _> + Send + Sync>
    })
}
fn main() {
    let group = Arc::new(Group {
        entries: vec![Value(40), Value(2)],
    });
    println!("{}", sum(&group));
}
