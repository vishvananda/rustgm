fn f(x: &mut for<'a, 'b> fn(&'a u8, &'a u8, &'b u8)) {
    let _: &mut for<'a, 'b> fn(&'a u8, &'b u8, &'b u8) = x;
}
fn main() {}
