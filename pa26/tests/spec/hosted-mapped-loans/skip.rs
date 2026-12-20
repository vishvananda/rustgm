fn collect(input: &mut impl Iterator<Item = String>) -> Vec<String> {
    let mut result = Vec::new();
    while let Some(s) = input.next() {
        result.push(s);
    }
    result
}
fn main() {
    let mut source = ["red", "blue"].into_iter().map(String::from).skip(0);
    let values = collect(&mut source);
    assert_eq!(values, ["red", "blue"]);
}
