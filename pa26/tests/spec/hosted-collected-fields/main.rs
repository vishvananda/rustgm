struct Request {
    object: u8,
}
fn owner(input: u8) -> Option<u8> {
    Some(input)
}
fn requests(input: &[u8]) -> Result<Vec<Request>, ()> {
    let mut returning = input
        .iter()
        .filter(|val| **val != 0)
        .map(|object| {
            let n = owner(*object).ok_or(())?;
            Ok(Request { object: n })
        })
        .collect::<Result<Vec<_>, _>>()?;
    returning.sort_unstable_by_key(|request| request.object);
    returning.dedup_by_key(|request| request.object);
    Ok(returning)
}
fn main() {
    let output = requests(&[3, 3, 0, 1]).unwrap();
    assert_eq!(output.len(), 2);
    assert_eq!(output[0].object, 1);
}
