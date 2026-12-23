fn swap(a: &mut u32, b: &mut u32) {
    let t = *a;
    *a = *b;
    *b = t;
}

fn either(p: &mut (u32, u32, u32), n: u32) -> u32 {
    match p {
        (a, b, _) | (b, a, _) | (_, b, a) if *a == n => {
            swap(a, b);
            *a += 100;
            *b
        }
        (_, _, c) => {
            *c += 1;
            0
        }
    }
}

fn check(n: u32, result: u32, x: u32, y: u32, z: u32) {
    let mut p = (1, 2, 3);
    let got = either(&mut p, n);
    let ok = got == result && p.0 == x && p.1 == y && p.2 == z;
    let _ = 1 / (ok as u32);
}

fn main() {
    check(1, 1, 102, 1, 3);
    check(2, 2, 2, 101, 3);
    check(3, 3, 1, 3, 102);
    check(4, 0, 1, 2, 4);
}
