const EXTRAS: [&str; 2] = ["bar", "baz"];

fn check(names: &[&str]) {
    assert_eq!(names, ["foo", "bar", "baz"]);
}

fn main() {
    let names = vec![String::from("foo")];
    let names: Vec<&'static str> = names
        .iter()
        .map(String::as_str)
        .chain(EXTRAS)
        .collect::<Vec<_>>();
    check(&names);
}
