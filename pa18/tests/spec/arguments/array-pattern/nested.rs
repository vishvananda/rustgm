enum Outcome<T, E> {
    Ready(T),
    Failed(E),
}

fn make<T>() -> T {
    loop {}
}

fn main() {
    let input = make();
    match input {
        Outcome::Ready([x]) => {
            let _: u8 = x;
        }
        Outcome::Failed(code) => {
            let _: i32 = code;
        }
    }
}
