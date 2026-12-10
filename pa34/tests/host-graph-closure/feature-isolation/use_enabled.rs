fn main() {
    let got = cfg_dep::gated_value() + cfg_dep::always_present();
    let _ = 1u8 / ((got == 43) as u8);
}
