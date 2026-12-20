fn collect(input: &mut impl Iterator<Item = String>) -> Vec<String> {
    let mut result = Vec::new();
    while let Some(s) = input.next() {
        result.push(s);
    }
    result
}
fn main() {
    let a = 1;
    let b = &a;
    let c = &b;
    assert_eq!(**c, 1);
    let mut source = ["red", "blue"].into_iter().map(String::from);
    let values = collect(&mut source);
    assert_eq!(values, ["red", "blue"]);
}
