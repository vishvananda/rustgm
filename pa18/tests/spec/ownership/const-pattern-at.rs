fn f<const N: usize>() {
    let N @ _ = 3usize;
}
fn main() {
    f::<3>();
}
