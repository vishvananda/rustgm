struct Buffer<T, const N: usize = 2>([T; N]);

fn main() {
    let value = Buffer::<u8>([4, 5, 6]);
    let _ = 1 / ((value.0[0] == 4) as u8);
}
