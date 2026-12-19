static TABLE: [u8; 2] = [20, 22];

fn main() {
    let item = &mut TABLE[0];
    *item = 0;
}
