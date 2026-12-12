fn f(x: &mut for<'a> fn(&'a u8, &'a u8)) {
    let _: &mut for<'a> fn(&'a u8, &'a u8) = x;
}
fn main() {}
