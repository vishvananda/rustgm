fn collect(input: &mut impl Iterator<Item = String>) -> Vec<String> {
    let mut result = Vec::new();
    while let Some(s) = input.next() {
        let previous = &result;
        result.push(s);
        let _len = previous.len();
    }
    result
}
fn main() {
    let mut source = ["red", "blue"].into_iter().map(String::from);
    let values = collect(&mut source);
    assert_eq!(values, ["red", "blue"]);
}
