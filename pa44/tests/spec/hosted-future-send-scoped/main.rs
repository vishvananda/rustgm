fn require<T: Send>(_: T) {}
async fn tick() {}

fn main() {
    require(async {
        {
            let pointer = std::rc::Rc::new(1);
            drop(pointer);
        }
        tick().await;
    });
}
