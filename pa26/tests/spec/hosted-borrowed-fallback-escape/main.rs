struct Part<'a> {
    key: &'a u16,
}
struct Query<'a> {
    state: &'a u16,
}
fn selected(state: &u16) -> Result<Vec<Part<'_>>, u8> {
    Ok(vec![Part { key: state }])
}
fn value<'a>(query: &mut Query<'_>, supplied: Option<&[Part<'a>]>) -> Result<&'a u16, u8> {
    let fallback;
    let chosen = if let Some(items) = supplied {
        items
    } else {
        fallback = selected(query.state)?;
        &fallback
    };
    Ok(chosen[0].key)
}
fn main() {}
