struct Row(u8, Vec<u8>);
fn main() {
    let mut bytes = Vec::new();
    let rows = vec![Row(7, vec![2, 3]), Row(8, vec![5])];
    let values: Vec<_> = rows
        .into_iter()
        .map(|row| {
            bytes.extend(row.1);
            let _ = row.1.len();
            row.0
        })
        .collect();
    assert_eq!(values, [7, 8]);
    assert_eq!(bytes, [2, 3, 5]);
}
