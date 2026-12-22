#[target_feature(enable = "avx")]
fn enhanced(n: u8) -> u8 { n }
fn ordinary(n: u8) -> u8 { n }

pub fn choose(b: bool) -> u8 {
    let call = if b { ordinary } else { enhanced };
    call(7)
}
