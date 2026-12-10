fn main() {
    let got = capped_dep::exported_value();
    let _ = 1u8 / ((got == 9) as u8);
}
