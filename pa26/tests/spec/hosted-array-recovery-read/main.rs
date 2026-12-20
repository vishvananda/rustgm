fn main() {
    let groups = vec![vec![1i32], vec![]];
    let values = groups
        .iter()
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>();
    let [group] = values
        .try_into()
        .unwrap_or_else(|_| panic!("expected one row"));
    assert_eq!(group[0], 1);
    assert_eq!(groups[0], [1]);
}
