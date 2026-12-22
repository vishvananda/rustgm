fn main() {
    let slice = |a| a as &[u8];
    let view;
    {
        let bytes = [3u8, 4];
        view = slice(&bytes);
    }
    let _ = view[1];
}
