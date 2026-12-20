static RIGHT: [u32; 1] = [42];
fn choose<'a>(left: &'a [u32; 1], right: &'static [u32; 1]) -> &'static [u32; 1] {
    let mut a = [right];
    let local = [1];
    a[0] = &local;
    a[0]
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let left = [42u32];
    if choose(&left, &RIGHT)[0] != 42 {
        let _ = fail(0);
    }
}
