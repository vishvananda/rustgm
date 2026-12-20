trait Seed<'de> {}
fn borrow(seed: &dyn Seed) -> &u8 {
    &0
}
fn main() {}
