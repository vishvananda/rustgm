#[test]
fn from_outside() {
    assert_eq!(calc::double(5), 10);
}

#[test]
#[should_panic(expected = "overflow")]
fn overflows() {
    let _ = calc::double(u32::MAX);
}
