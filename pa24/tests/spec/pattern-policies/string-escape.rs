fn select(word: &str) -> &'static str {
    let parse = |input| match input {
        "yes" => "ok",
        _ => input,
    };
    parse(word)
}

fn main() {
    let _ = 1 / ((select("yes") == "ok" && select("no") == "no") as u32);
}
