fn update(a: &mut u32, b: &mut u32) {
    *a += *b;
}

fn choose(p: &mut (u32, u32, u32)) {
    match p {
        (a, b, 0) | (b, a, 1) => update(a, b),
        _ => {}
    }
}

fn main() {}
