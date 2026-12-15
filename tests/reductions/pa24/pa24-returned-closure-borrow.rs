pub fn run(mut x: u8) -> u8 {
    let outer = || || x;
    let inner = outer();
    #[cfg(overlap)]
    {
        x += 1;
    }
    inner()
}
