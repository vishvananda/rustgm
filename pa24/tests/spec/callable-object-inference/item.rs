fn same<K: PartialEq>(key: &dyn Fn(&[u8], &u8) -> K) -> bool {
    key(&[1], &2) == key(&[2], &1)
}

fn sum(a: &[u8], b: &u8) -> u8 {
    a[0] + *b
}

fn main() {
    if !same(&sum) {
        let _ = fail(0);
    }
}

fn fail(n: u8) -> u8 {
    1 / n
}
