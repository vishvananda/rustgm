fn code(word: &str) -> u8 {
    let parse = |input| match input {
        "yes" => 1u8,
        _ => 2,
    };
    parse(word)
}

fn main() {
    let _ = 1 / ((code("yes") == 1 && code("no") == 2) as u32);
}
