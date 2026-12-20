struct Part<'a> {
    key: &'a u16,
}
struct Query<'a> {
    state: &'a u16,
}
fn selected(state: &u16) -> Result<Vec<Part<'_>>, u8> {
    Ok(vec![Part { key: state }])
}
fn value(query: &mut Query<'_>, supplied: Option<&[Part<'_>]>) -> Result<u16, u8> {
    let fallback;
    let chosen = match supplied {
        Some(items) => items,
        None => {
            fallback = selected(query.state)?;
            &fallback
        }
    };
    Ok(*chosen[0].key)
}
fn main() {
    let mut query = Query { state: &9 };
    let parts = [Part { key: &13 }];
    assert_eq!(value(&mut query, None).unwrap(), 9);
    assert_eq!(value(&mut query, Some(&parts)).unwrap(), 13);
}
