fn collect(input: &mut impl Iterator<Item = String>) -> Vec<String> {
    let mut result = Vec::new();
    for s in input {
        result.push(s);
    }
    result
}
fn main() {
    let mut source = ["red", "blue"].into_iter().map(String::from);
    let values = collect(&mut source);
    assert_eq!(values, ["red", "blue"]);
}
