fn make<T>() -> T {
    loop {}
}

fn check() {
    let [x] = make();
    let _: u8 = x;
}

fn main() {
    let input: [u8; 1] = [3];
    let n = match input {
        [x] => x,
    };
    let _ = 1 / ((n == 3) as u8);
}
