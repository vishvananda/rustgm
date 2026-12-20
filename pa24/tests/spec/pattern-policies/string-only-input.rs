fn select(word: &str) -> &str {
    let parse = |input| match input {
        "yes" => input,
        _ => input,
    };
    parse(word)
}

fn main() {
    let _ = 1 / ((select("yes") == "yes" && select("no") == "no") as u32);
}
