#[derive(Debug, PartialEq)]
enum Fault {
    Empty,
}

fn active(inputs: &[Option<u32>], tags: &[u16]) -> Result<bool, Fault> {
    inputs
        .iter()
        .map(|entry| {
            let id = entry.ok_or(Fault::Empty)?;
            #[cfg(wrong)]
            let _: u16 = id;
            let tag = u16::try_from(id).map_err(|_| Fault::Empty)?;
            Ok(tags.iter().any(|item| *item == tag))
        })
        .try_fold(false, |found, hit| Ok(found || hit?))
}

fn main() {
    assert_eq!(active(&[Some(3), Some(4)], &[4]), Ok(true));
    assert_eq!(active(&[Some(1)], &[4]), Ok(false));
    assert_eq!(active(&[None], &[4]), Err(Fault::Empty));
    assert_eq!(active(&[Some(4), None], &[4]), Ok(true));
}
