fn add<'a>(left: &'a u16, right: Option<&u16>) -> &'a u16 {
    let (state, extra) = right.map_or_else(|| (left, 2), |state| (state, 0));
    state
}
fn main() {}
