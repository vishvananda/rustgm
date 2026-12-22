fn make<T>() -> T {
    loop {}
}

fn main() {
    if let [x] = make() {
        let _: u8 = x;
    }
}
