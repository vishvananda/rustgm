fn select(word: &str) -> &str {
    let parse = |input| match input {
        "yes" => "ok",
        "no" => input,
        _ => input,
    };
    parse(word)
}

fn main() {
    let _ =
        1 / ((select("yes") == "ok" && select("no") == "no" && select("other") == "other") as u32);
}
