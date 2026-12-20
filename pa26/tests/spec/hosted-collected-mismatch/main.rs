struct Request {
    object: u8,
}
#[derive(Debug)]
struct Failure;
fn requests(input: &[u8]) -> Result<Vec<Request>, Failure> {
    let mut returning = input
        .iter()
        .map(|object| {
            let n = Some(*object).ok_or(Failure)?;
            Ok(Request { object: n })
        })
        .collect::<Result<Vec<_>, u8>>()?;
    returning.sort_unstable_by_key(|request| request.object);
    returning.dedup_by_key(|request| request.object);
    Ok(returning)
}
fn main() {
    let output = requests(&[3, 3, 1]).unwrap();
    assert_eq!(output.len(), 2);
    assert_eq!(output[0].object, 1);
}
