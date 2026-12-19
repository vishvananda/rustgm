// Exact slices of integer literals, such as byte strings, are coverage classes
// when every slice pattern of their type in the match is one. A repeated literal
// is unreachable. A prefix pattern of the same type keeps the element encoding.
fn bytes(x: &[u8]) -> u32 {
    match x {
        b"alpha" => 0,
        b"be" => 1,
        b"" => 2,
        b"gamma" => 3,
        b"be" => 4,
        _ => 5,
    }
}

fn words(x: &[u16]) -> u32 {
    match x {
        [1, 2] => 0,
        [3] => 1,
        [1, 2] => 2,
        _ => 3,
    }
}

fn mixed(x: &[u8]) -> u32 {
    match x {
        b"ab" => 0,
        [b'a', ..] => 1,
        b"ac" => 2,
        _ => 3,
    }
}

fn main() {
    let _ = bytes(b"be") + words(&[3]) + mixed(b"ab");
}
