fn main() {
    let mut v = 1u32;
    let f = async { v };
    v = 4;
    drop(f);
    println!("{}", v);
}
