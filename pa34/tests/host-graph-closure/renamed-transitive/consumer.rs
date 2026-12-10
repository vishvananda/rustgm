fn main() {
    let got = renamed_mid::mid_value();
    let _ = 1u8 / ((got == 21) as u8);
}
