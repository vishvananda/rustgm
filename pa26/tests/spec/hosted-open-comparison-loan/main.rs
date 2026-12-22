fn main() {
    let mut result: Result<u16, String> = Ok(1);
    let borrowed = result.as_ref();
    assert_eq!(borrowed, Ok(&1));
    result = Ok(2);
    assert_eq!(borrowed, result.as_ref());
}
