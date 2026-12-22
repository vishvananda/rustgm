#[target_feature(enable = "avx")]
fn enhanced(n: u8) -> u8 { n }
fn ordinary(n: u8) -> u8 { n }

#[target_feature(enable = "avx2")]
pub fn choose(b: bool) -> u8 {
    let call = if b { enhanced } else { ordinary };
    call(7)
}
