const DATA: [u8; 3] = [1, 2, 3];
static VIEW: &[u8] = &DATA[1..3];

fn main() {
    let _ = VIEW[0];
}
