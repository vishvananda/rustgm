#[derive(Clone)]
struct Width(usize);
#[cfg(not(no_copy))]
impl Copy for Width {}
static WIDTH: Width = Width(4);
const FIRST: Width = WIDTH;
struct Buffer([u8; FIRST.0]);
fn main() {
    let x = Buffer([3; 4]);
    println!("{}", x.0.len());
}
