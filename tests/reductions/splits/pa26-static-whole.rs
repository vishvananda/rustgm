const DATA: [u8; 3] = [1, 2, 3];
static VIEW: &[u8] = &DATA;

fn main() {
    let _ = VIEW[0];
}
