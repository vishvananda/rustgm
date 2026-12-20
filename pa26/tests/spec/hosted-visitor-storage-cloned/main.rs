fn invoke(f: impl FnOnce()) {
    f()
}

fn main() {
    let mut out = Vec::new();
    invoke(|| {
        let x = vec![String::from("a"), String::from("b")];
        out.extend(x.iter().cloned());
    });
    assert_eq!(out[0], "a");
    assert_eq!(out[1], "b");
}
