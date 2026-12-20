fn select(word: &str) -> &str {
    let parse = |input| {
        let _ = match input {
            "yes" => 1,
            _ => 2,
        };
        if input == "yes" { "ok" } else { input }
    };
    parse(word)
}

fn main() {
    let _ = 1 / ((select("yes") == "ok" && select("no") == "no") as u32);
}
