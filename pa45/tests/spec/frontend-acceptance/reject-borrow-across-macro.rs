macro_rules! double_mut {
    ($x:ident) => {{
        let a = &mut $x;
        let b = &mut $x;
        *a += 1;
        *b += 1;
    }};
}

fn main() {
    let mut v = 0u32;
    double_mut!(v);
}
