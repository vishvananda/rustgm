fn fail(n: u8) -> u8 {
    1 / n
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn compare(left: &str, right: &str) -> u8 {
    if left == right {
        1
    } else if left < right {
        2
    } else {
        3
    }
}

fn main() {
    check(compare("é🌿", "é🌿") == 1);
    check(compare("", "a") == 2);
    check(compare("é", "é🌿") == 2);
    check(compare("élan", "éclair") == 3);
    check(compare("🌿", "é") == 3);
}
