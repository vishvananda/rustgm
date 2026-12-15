fn main() {
    let mut data = [1u8, 2];
    let view = &mut data[(data[0] as usize)..2];
    view[0] = 9;
}
