trait Convention {}
impl<R> Convention for extern "system" fn() -> R {}
impl<R> Convention for extern "C" fn() -> R {}

unsafe extern "system" fn next(x: i32) -> i32 { x + 1 }

fn main() {
    let callback: unsafe extern "system" fn(i32) -> i32 = next;
    let _ = 1 / ((unsafe { callback(3) } == 4) as i32);
}
