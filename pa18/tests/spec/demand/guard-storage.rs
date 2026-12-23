struct Check(u32);

impl Drop for Check {
    fn drop(&mut self) {
        let _ = 1 / ((self.0 == 17) as u32);
    }
}

fn classify<const SPECIAL: bool>(n: u32) -> u32 {
    match n {
        7 if SPECIAL => 70,
        0 => 10,
        1 => 11,
        2 => 12,
        3 => 13,
        4 => 14,
        5 => 15,
        6 => 16,
        7 => 17,
        8 => 18,
        9 => 19,
        10 => 20,
        11 => 21,
        _ => 0,
    }
}

fn short() {}

fn main() {
    let _check = Check(classify::<false>(7));
    short();
}
