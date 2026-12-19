//! Catch the panics of checked operations in a dependency, and of the same
//! operations in this crate.
extern crate pa40_guards;

use std::{
    hint::black_box,
    panic::{catch_unwind, set_hook},
};

fn double(value: u32) -> u32 {
    value * 2
}

fn pick(values: &[u8], index: usize) -> u8 {
    values[index]
}

fn share(total: i32, parts: i32) -> i32 {
    total / parts
}

fn report<T: std::fmt::Debug>(name: &str, run: impl FnOnce() -> T + std::panic::UnwindSafe) {
    match catch_unwind(run) {
        Ok(value) => println!("{name}: {value:?}"),
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|message| (*message).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            println!("{name} panicked: {message}");
        }
    }
}

fn main() {
    set_hook(Box::new(|_| {}));
    let values = [7, 9];
    match std::env::args().nth(1).as_deref() {
        Some("dependency") => {
            report("double", || pa40_guards::double(black_box(21)));
            report("double", || pa40_guards::double(black_box(u32::MAX)));
            report("pick", || pa40_guards::pick(&values, black_box(5)));
            report("share", || pa40_guards::share(7, black_box(0)));
        }
        Some("local") => {
            report("double", || double(black_box(21)));
            report("double", || double(black_box(u32::MAX)));
            report("pick", || pick(&values, black_box(5)));
            report("share", || share(7, black_box(0)));
        }
        _ => std::process::exit(2),
    }
}
