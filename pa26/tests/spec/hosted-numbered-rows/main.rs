#[derive(Clone, Copy)]
enum Input {
    Direct(u16),
    Ref(u8),
}

struct Item {
    number: u32,
    found: Option<u16>,
    index: Option<u8>,
}
fn lookup(index: u8) -> Result<Option<u16>, ()> {
    if index == 0 {
        return Err(());
    }
    Ok(Some(index as u16 + 1))
}
fn rows(values: &[Input]) -> Result<Vec<Item>, ()> {
    #[cfg(wrong)]
    let start = 1i32;
    #[cfg(not(wrong))]
    let start = 1;
    values
        .iter()
        .copied()
        .zip(start..)
        .map(|(value, number)| {
            let (found, index) = match value {
                Input::Direct(x) => (Some(x), None),
                Input::Ref(i) => (lookup(i)?, Some(i)),
            };
            Ok(Item {
                number,
                found,
                index,
            })
        })
        .collect()
}
fn main() {
    let items = rows(&[Input::Direct(6), Input::Ref(3)]).unwrap();
    assert_eq!(items[1].number, 2);
    assert_eq!(items[0].found, Some(6));
    assert_eq!(items[1].index, Some(3));
    assert!(rows(&[Input::Ref(0)]).is_err());
}
