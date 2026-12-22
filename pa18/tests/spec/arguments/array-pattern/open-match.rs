fn make<T>() -> T {
    loop {}
}

fn main() {
    let input = make();
    match input {
        [x] => {
            let _: u8 = x;
        }
    }
}
