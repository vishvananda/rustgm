fn update(a: &mut u32, b: &mut u32) {
    *a += *b;
}

fn choose(p: &mut (u32, u32), same: bool) {
    match p {
        (a, b) | (b, a) if *a > 0 => {
            let selected = if same { &mut *a } else { &mut *b };
            update(selected, a);
        }
        _ => {}
    }
}

fn main() {}
