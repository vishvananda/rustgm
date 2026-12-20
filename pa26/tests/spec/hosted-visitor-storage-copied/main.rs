fn invoke(f: impl FnOnce()) {
    f()
}

fn main() {
    let mut out = Vec::new();
    invoke(|| {
        let x = vec![4u32, 7];
        out.extend(x.iter().copied());
    });
    assert_eq!(out, vec![4, 7]);
}
