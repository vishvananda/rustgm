#![feature(coroutines, stmt_expr_attributes)]

fn main() {
    let _generated = #[coroutine]
    #[coroutine]
    || {
        yield 3u8;
    };
}
