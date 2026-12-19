struct Fill<const N: usize>;
impl<const N: usize> Fill<N> {
    const ROW: [u8; N] = [7; N];
}
fn row<const K: usize>() -> [u8; K] {
    Fill::ROW
}
fn main() {
    let data: [u8; 3] = Fill::ROW;
    let other = row::<6>();
    let _ = 1 / ((data[2] == 7 && other[5] == 7) as u32);
}
