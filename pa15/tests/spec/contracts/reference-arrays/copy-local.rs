static RIGHT: u32 = 7;
fn choose<'a, 'b>(left: &'a u32, right: &'b u32) -> &'a u32 {
    let first = [right];
    let mut current = first;
    let tmp = 7;
    current[0] = &tmp;
    current[0]
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let a = 35u32;
    if *choose(&a, &RIGHT) != 42 {
        let _ = fail(0);
    }
}
