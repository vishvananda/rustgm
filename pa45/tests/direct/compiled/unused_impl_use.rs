use unused_impl_common::Kind;

fn main() {
    // Only unused_impl_common::Kind<u8> is linked; unused_impl_dep's Kind<u16>
    // impl must not cause ambiguity when unused_impl_dep is never referenced.
    assert_eq!(().kind_id(), 7);
}
