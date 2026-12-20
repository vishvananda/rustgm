fn combine<T>(_x: T) -> u32 {
    let inc = |x| x + 1;
    inc(41u32)
}
fn main() {
    println!("{}", combine(23));
}
