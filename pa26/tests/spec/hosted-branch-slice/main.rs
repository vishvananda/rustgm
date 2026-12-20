fn choose(flag: bool) -> Box<[u8]> {
    if flag {
        Box::new([40])
    } else {
        #[cfg(not(wrong))]
        let result = Box::new([1, 1]);
        #[cfg(wrong)]
        let result = Box::new([1u16, 1]);
        result
    }
}
fn main() {
    println!("{}", choose(true)[0] + choose(false)[0] + choose(false)[1]);
}
