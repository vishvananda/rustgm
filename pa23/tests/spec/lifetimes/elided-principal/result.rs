trait Seed<'de> {}
fn forward<'a>(seed: &'a dyn Seed<'a>) -> &'a dyn Seed {
    seed
}
fn main() {}
