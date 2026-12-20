struct Number<T>(T);
static RIGHT: Number<u32> = Number(42);
fn choose<'a>(left: &'a Number<u32>, right: &'static Number<u32>) -> u32 {
    let mut a = [right];
    a[0] = left;
    a[0].0
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let left = Number(42u32);
    if choose(&left, &RIGHT) != 42 {
        let _ = fail(0);
    }
}
