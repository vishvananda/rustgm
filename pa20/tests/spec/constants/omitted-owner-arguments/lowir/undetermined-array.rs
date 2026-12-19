struct Fill<T, const N: usize>(T);
impl<T, const N: usize> Fill<T, N> {
    const ARRAY: [u8; N] = [7; N];
}
fn main() {
    let _data: [u8; 8] = Fill::ARRAY;
}
