fn select_static() -> &'static str {
    "ok"
}
fn select(word: &str) -> &str {
    let parse = |input| match input {
        "yes" => select_static(),
        _ => input,
    };
    parse(word)
}

fn main() {
    let _ = 1 / ((select("yes") == "ok" && select("no") == "no") as u32);
}
