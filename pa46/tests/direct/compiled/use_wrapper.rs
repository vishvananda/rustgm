fn main() {
    let value = wrapper::sample();
    assert_eq!(*value.get(), 42);
    assert_eq!(*value, 42);
}
