fn main() {
    // Transitive dependency `leaf` is not bound by extern alias here.
    let _ = leaf::leaf_value();
}
