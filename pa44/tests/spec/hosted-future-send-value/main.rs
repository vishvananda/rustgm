fn require<T: Send>(_: T) {}
async fn tick() {}

fn main() {
    require(async {
        let value = 9;
        tick().await;
        assert_eq!(value, 9);
    });
}
