//! The attribute emits the original item, so its contents must be checked.
#[probe::stamp(retained)]
unsafe extern "C" {
    type Handle<T>;
}
