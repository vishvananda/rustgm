fn main() {
    let parse = |input| match input {
        "yes" => "ok",
        _ => input,
    };
    let text = parse("no");
    let _ = 1 / ((text == "no") as u32);
}
