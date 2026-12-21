fn values<T: Default>() -> Vec<T> {
    vec![T::default(), T::default(), T::default()]
}

fn main() {
    let data = values();
    let first = data.iter().cloned().take(1).collect();
    let rest = data.iter().copied().skip(1).collect();
    let pair: (Vec<usize>, Vec<usize>) = (first, rest);
    #[cfg(wrong)]
    let _: Vec<u8> = data;
    println!("{:?}", pair);
}
