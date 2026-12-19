fn main() {
    let parse = |value| match value {
        b"yes" => 1u8,
        _ => 2,
    };
    let _ = parse(b"yes");
}
