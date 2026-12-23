fn main() {
    let x: u8 = std::hint::black_box(255);
    println!("{}", std::ops::Add::add(x, 1));
}
