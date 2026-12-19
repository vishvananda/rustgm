fn same<K: PartialEq>(key: &dyn Fn(&[u8], &u8) -> K, test: &mut dyn FnMut(&[u8]) -> bool) -> bool {
    let row = [1u8];
    test(&row) && key(&row, &2) == key(&[2], &1)
}

fn main() {
    let bias = 5u8;
    let key = |a: &[u8], b: &u8| (a[0] + *b, bias);
    let mut calls = 0;
    let equal = same(&key, &mut |t| {
        calls += 1;
        t[0] == 1
    });
    if !equal || calls != 1 {
        let _ = fail(0);
    }
}

fn fail(n: u8) -> u8 {
    1 / n
}
