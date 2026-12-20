fn check(v: &[(u8, &[u8])]) {
    assert!(v[0].1.is_empty());
}

fn main() {
    let mut v = [1].into_iter().map(|i| (i, &[][..])).collect::<Vec<_>>();
    v.push((2, &[false]));
    check(&v);
}
