#[derive(Copy, Clone)]
struct Width<T>(T);
#[cfg_attr(not(no_copy), derive(Copy))]
#[derive(Clone)]
struct Bits(usize);
const WIDTHS: [Width<Bits>; 2] = [Width(Bits(4)), Width(Bits(9))];
const FIRST: Width<Bits> = WIDTHS[0];
struct Buffer([u8; FIRST.0.0]);
fn main() {
    let x = Buffer([3; 4]);
    println!("{}", x.0.len());
}
