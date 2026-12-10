fn main() {
    // base_tag = 10 + len("roundtrip") = 19; combine(11) = 41
    let got = renamed_mid::combine(11);
    let _ = 1u8 / ((got == 41) as u8);
}
