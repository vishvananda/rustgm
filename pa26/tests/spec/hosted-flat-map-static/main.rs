#[derive(Clone, Copy)]
struct Rule(u8);
struct Group {
    rule: Rule,
    selected: Vec<u8>,
}
fn any<T, E>(
    input: impl IntoIterator<Item = T>,
    mut check: impl FnMut(T) -> Result<bool, E>,
) -> Result<bool, E> {
    for value in input {
        if check(value)? {
            return Ok(true);
        }
    }
    Ok(false)
}
fn need_static(item: &'static u8) -> &'static u8 {
    item
}
fn run(groups: &[Group]) -> Result<bool, ()> {
    any(
        groups
            .iter()
            .flat_map(|group| group.selected.iter().map(|item| (group.rule, item))),
        |(rule, item)| Ok(rule.0 == *need_static(item)),
    )
}
fn main() {
    let groups = [Group {
        rule: Rule(4),
        selected: vec![0, 4],
    }];
    assert_eq!(run(&groups), Ok(true));
}
