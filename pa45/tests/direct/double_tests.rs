//! Tests that expect a dependency's overflow check to unwind.
#[test]
fn doubles() {
    assert_eq!(double::double(21), 42);
}

#[test]
#[should_panic(expected = "attempt to multiply with overflow")]
fn overflows_in_the_dependency() {
    let _ = double::double(u32::MAX);
}

#[test]
fn overflow_is_caught() {
    let caught = std::panic::catch_unwind(|| double::double(u32::MAX / 2 + 1));
    assert!(caught.is_err());
}
