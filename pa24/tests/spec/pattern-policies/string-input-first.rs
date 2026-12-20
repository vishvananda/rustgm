fn select(word: &str) -> &str {
    let parse = |input| match input {
        "no" => input,
        _ => "ok",
    };
    parse(word)
}

fn main() {
    let _ = 1 / ((select("yes") == "ok" && select("no") == "no") as u32);
}
