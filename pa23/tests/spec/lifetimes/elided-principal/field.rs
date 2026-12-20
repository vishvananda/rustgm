trait Seed<'de> {}
struct Owner<'a> {
    item: &'a dyn Seed,
}
fn main() {}
