#![feature(coroutines, stmt_expr_attributes)]

fn main() {
    let _generated = #[coroutine()]
    || {
        yield 3u8;
    };
}
