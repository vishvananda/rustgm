fn main() {
    let make = |tag| move |x: u32| (tag, x);
    let a = make(4u32);
    let b = make(5u32);
    let x = a(10);
    let y = b(10);
    let _ = 1 / ((x.0 == 4 && x.1 == 10 && y.0 == 5) as i32);
}
