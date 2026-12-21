fn require<T: Sync>(_: T) {}
async fn tick() {}

fn main() {
    require(async {
        let value = std::cell::Cell::new(1u32);
        tick().await;
        value.get();
    });
}
