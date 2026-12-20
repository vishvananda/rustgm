fn pair() -> &'static [u8; 2] {
    &base::Palette::PAIR
}

fn main() {
    let bytes = pair();
    let _ = 1u32 / ((bytes[0] == 17 && bytes[1] == 29) as u32);
}
