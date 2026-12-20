fn collect(input: &mut impl Iterator<Item = String>) -> Vec<String> {
    let mut result = Vec::new();
    while let Some(s) = input.next() {
        result.push(s);
    }
    result
}
fn main() {
    let red = String::from("red");
    let mut source = [red.as_str(), "blue"].into_iter().map(String::from);
    let values = collect(&mut source);
    assert_eq!(values, ["red", "blue"]);
}
