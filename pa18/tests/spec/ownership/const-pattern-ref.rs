fn f<const N: usize>() {
    let ref N = 3usize;
}
fn main() {
    f::<3>();
}
