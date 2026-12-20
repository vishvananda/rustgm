fn words() -> String {
    let mut values = vec!["separate", "compilation"];
    values.push("works");
    values.join(" ")
}

fn main() {
    println!("{}", words());
}

#[test]
fn original_libraries() {
    assert_eq!(words(), "separate compilation works");
}
