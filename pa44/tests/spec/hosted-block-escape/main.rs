use std::future::Future;
fn bad() -> impl Future<Output = u32> {
    let n = 41u32;
    async { n + 1 }
}
fn main() {
    drop(bad())
}
