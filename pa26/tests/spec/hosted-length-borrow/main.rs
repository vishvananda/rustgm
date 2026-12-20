#[derive(Clone)]
struct Width(usize);
#[cfg(not(no_copy))]
impl Copy for Width {}
const WIDTHS: [Width; 2] = [Width(4), Width(8)];
const FIRST: Width = *&WIDTHS[0];
struct Buffer([u8; FIRST.0]);
fn main() {
    let x = Buffer([3; 4]);
    println!("{}", x.0.len());
}
