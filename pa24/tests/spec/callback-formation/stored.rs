struct Stored<T: 'static>(T);

fn count<T: 'static>(_value: T) -> u8 {
    let keep = || {
        let _slot: Stored<T>;
        7u8
    };
    keep()
}

fn main() {
    let _ = 1 / ((count(42u8) == 7) as u8);
}
