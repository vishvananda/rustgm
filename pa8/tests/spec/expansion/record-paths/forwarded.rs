enum Record {
    Value { value: u32 },
}
macro_rules! build {
    ($ty:ty, $ctor:path) => {
        fn make() -> $ty {
            $ctor { value: 42 }
        }
    };
}
macro_rules! forward {
    ($path:path) => {
        build!(Record, $path);
    };
}
forward!(Record::Value);
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let Record::Value { value } = make();
    if value != 42 {
        let _ = fail(0);
    }
}
