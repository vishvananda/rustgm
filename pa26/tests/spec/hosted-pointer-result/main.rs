use std::ptr;
struct Time {
    sec: u64,
}
fn inspect(t: Option<Time>) -> u32 {
    let p = t.as_ref().map(|r| r as *const _).unwrap_or(ptr::null());
    if p as usize == 0 {
        0
    } else {
        t.as_ref().unwrap().sec as u32
    }
}
fn main() {
    println!("{}", inspect(Some(Time { sec: 42 })) + inspect(None));
}
