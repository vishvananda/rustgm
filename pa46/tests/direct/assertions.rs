fn main() {
    println!("debug {}", cfg!(debug_assertions));
    debug_assert!(std::hint::black_box(1) == 2, "checked");
    println!("after");
}
