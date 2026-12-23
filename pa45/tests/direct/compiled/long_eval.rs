const fn count(n: u32) -> u32 {
    let mut i = 0;
    while i < n { i += 1; }
    i
}

#[cfg(short)]
pub const SHORT: u32 = count(1_999_000);

#[cfg(long)]
#[cfg_attr(permitted, allow(long_running_const_eval))]
pub const LONG: [u8; count(2_100_000) as usize - 2_099_999] = [0];
