fn main() {
    let x: u8 = std::hint::black_box(255);
    println!("{}", x + 1);
}
