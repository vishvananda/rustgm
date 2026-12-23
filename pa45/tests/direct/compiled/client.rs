fn total() -> u32 {
    a::left() + b::right() + a::score(1u16)
}

fn main() {
    println!("{}", total());
}

#[test]
fn compiled_dependencies() {
    assert_eq!(total(), 42);
}
