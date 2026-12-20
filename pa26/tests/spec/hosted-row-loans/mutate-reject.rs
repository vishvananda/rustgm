struct Row {
    values: Vec<u8>,
}
fn gather<'a>(values: &'a mut [u8], out: &mut Vec<&'a mut u8>) {
    for x in values {
        out.push(x);
    }
}
fn total(rows: &mut [Row]) -> u8 {
    let mut all = Vec::new();
    for row in rows.iter_mut() {
        gather(&mut row.values, &mut all);
        row.values.push(3);
    }
    let mut n = 0;
    for x in all {
        n += *x;
    }
    n
}
fn main() {
    let mut rows = [Row { values: vec![1, 2] }, Row { values: vec![3] }];
    assert_eq!(total(&mut rows), 6);
}
