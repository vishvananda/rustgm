fn choose(filter: impl FnMut(&&(usize, u32, u32)) -> bool) -> usize {
    let mut data = Vec::new();
    #[cfg(not(wrong))]
    let mut second = 1;
    #[cfg(wrong)]
    let mut second = 1u8;
    second += 1;
    data.push((42usize, 1u32, second));
    data.sort();
    let (n, _, _) = data
        .iter()
        .find(filter)
        .unwrap_or_else(|| panic!("missing"));
    *n
}

fn choose_float(filter: impl FnMut(&&(usize, u32, f32)) -> bool) -> usize {
    let mut data = Vec::new();
    let mut second = 1.0;
    second += 1.0;
    data.push((42usize, 1u32, second));

    let (n, _, _) = data
        .iter()
        .find(filter)
        .unwrap_or_else(|| panic!("missing"));
    *n
}

fn main() {
    println!("{}", choose(|&&(_, a, b)| a < b));
    println!("{}", choose_float(|&&(_, a, b)| (a as f32) < b));
}
