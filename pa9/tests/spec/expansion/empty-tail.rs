macro_rules! sum {
    ($n:ident;) => {};
    ($n:ident; $v:tt $($rest:tt)*) => {
        $n += $v;
        sum!($n; $($rest)*)
    };
}

fn main() {
    let mut n = 0u32;
    sum!(n; 2 3 4);
    let _ = 1 / ((n == 9) as u32);
}
