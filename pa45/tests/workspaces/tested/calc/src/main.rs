fn main() {
    println!("{}", calc::double(21));
}

#[test]
fn doubles_one() {
    assert_eq!(calc::double(1), 2);
}
