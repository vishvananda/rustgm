#![feature(c_variadic)]

unsafe extern "C" fn calculate(tag: u32, mut args: ...) -> i64 {
    let first = unsafe { args.next_arg::<i64>() };
    let mut copy = args.clone();
    let a = unsafe { args.next_arg::<f64>() };
    let b = unsafe { copy.next_arg::<f64>() };
    let mut total = 0;
    for _ in 0..8u32 {
        total += unsafe { args.next_arg::<i64>() };
    }
    let from_copy = unsafe { copy.next_arg::<i64>() * 10 + copy.next_arg::<i64>() };
    drop(copy);
    let end = unsafe { args.next_arg::<f64>() };
    i64::from(tag) * 1_000_000
        + first * 10_000
        + total * 100
        + (a * 2.0) as i64
        + (b * 2.0) as i64
        + from_copy
        + (end * 2.0) as i64
}

fn main() {
    let answer = unsafe {
        calculate(3, 11i64, 2.5f64, 2i64, 3i64, 5i64, 7i64, 11i64, 13i64, 17i64, 19i64, 17.5f64)
    };
    println!("{answer}");
}
