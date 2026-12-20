fn main() {
    let mut groups = vec![vec![1i32], vec![]];
    let values = groups
        .iter_mut()
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>();
    let [group] = values
        .try_into()
        .unwrap_or_else(|_| panic!("expected one row"));
    group.push(true);
    assert_eq!(groups[0], [1, 3]);
}
