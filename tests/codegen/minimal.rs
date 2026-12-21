// Keep the same library import, formatting and linker as the larger clients.
fn main() {
    println!("{}", std::hint::black_box(models::Id(7)).0);
}
