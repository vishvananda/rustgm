fn main() {
    let (both, pair, offset) = base::combine(1u8, 5, 2, 7);
    let _ = 1u32 / ((both == 19 && pair == 32 && offset == 5) as u32);
    let (both, pair, offset) = base::combine(1u16, 1, 8, 4);
    let _ = 1u32 / ((both == 14 && pair == 85 && offset == 1) as u32);
}
