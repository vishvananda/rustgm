fn kept(p: &mut (u32, u32), take: bool) -> u32 {
    let mut saved = &0;
    match p {
        (a, _)
            if {
                saved = a;
                take
            } =>
        {
            p.1 += 8;
            let sum = *saved + *a;
            *a = 70;
            sum
        }
        (3, b) => {
            *b = 9;
            1
        }
        _ => {
            p.0 += 5;
            0
        }
    }
}
fn check(ok: bool) {
    let _ = 1 / (ok as u32);
}

fn main() {
    let mut pair = (4, 2);
    check(kept(&mut pair, true) == 8 && pair.0 == 70 && pair.1 == 10);
    check(kept(&mut pair, false) == 0 && pair.0 == 75);
    pair.0 = 3;
    check(kept(&mut pair, false) == 1 && pair.1 == 9);
}
