#[derive(Debug)]
struct Error;

#[cfg(wrong_error)]
struct Other;
enum Destination {
    First(u8),
    Second(u8),
}
struct Group<T> {
    singles: Vec<T>,
    groups: Vec<Vec<T>>,
}
#[cfg(wrong_error)]
fn present(_: u8) -> Result<u8, Other> {
    Err(Other)
}

#[cfg(not(wrong_error))]
fn present(key: u8) -> Result<u8, Error> {
    if key == 0 { Err(Error) } else { Ok(key) }
}
fn translate(input: &[Group<Destination>]) -> Result<Vec<Group<u8>>, Error> {
    let read = |value: &Destination| match value {
        Destination::First(key) => Ok(*key),
        Destination::Second(key) => Ok(present(*key)?),
    };
    let out = input
        .iter()
        .map(|group| {
            Ok(Group {
                singles: group
                    .singles
                    .iter()
                    .map(&read)
                    .collect::<Result<_, Error>>()?,
                groups: group
                    .groups
                    .iter()
                    .map(|part| part.iter().map(&read).collect())
                    .collect::<Result<_, Error>>()?,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(out)
}
fn main() {
    let ok = Group {
        singles: vec![Destination::First(7)],
        groups: vec![vec![Destination::Second(4)]],
    };
    let out = translate(&[ok]).unwrap();
    assert!(
        matches!(out.as_slice(), [Group {singles, groups}] if singles==&[7] && groups==&[vec![4]])
    );
    let bad = Group {
        singles: vec![],
        groups: vec![vec![Destination::Second(0)]],
    };
    assert!(translate(&[bad]).is_err());
}
