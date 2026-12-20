enum Record {
    Value { value: u32 },
}
macro_rules! build {
    ($ty:ty, $ctor:path) => {
        fn make() -> $ty {
            match true {
                _ => $ctor { value: 42 },
            }
        }
    };
}
build!(Record, Record::Value);
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let Record::Value { value } = make();
    if value != 42 {
        let _ = fail(0);
    }
}
