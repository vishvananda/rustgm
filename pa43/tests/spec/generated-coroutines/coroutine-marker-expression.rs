#![feature(coroutines)]

fn main() {
    let _generated = #[coroutine]
    || {
        yield 3u8;
    };
}
