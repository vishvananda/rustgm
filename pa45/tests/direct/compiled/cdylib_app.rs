unsafe extern "C" {
    fn shared_bump() -> usize;
}
fn main() {
    let a = unsafe { shared_bump() };
    let b = cdylib_dep::bump();
    let c = unsafe { shared_bump() };
    println!("{} {} {}", a, b, c);
}
