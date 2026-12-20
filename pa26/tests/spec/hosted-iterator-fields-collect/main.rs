fn check(rows: &[(String, u8, &[&str])]) {
    assert_eq!(rows.len(), 2);
    for (_, n, labels) in rows {
        assert_eq!(*n, 1);
        assert!(labels.is_empty());
    }
}

fn main() {
    let mut rows = [("sun", "shine")]
        .into_iter()
        .map(|(a, b)| (a.to_string() + b, 1, &[][..]))
        .collect::<Vec<_>>();
    rows.push((String::from("moon"), 1, &[]));
    check(&rows);
}
