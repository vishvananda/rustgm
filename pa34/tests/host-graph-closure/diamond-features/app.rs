fn main() {
    // base_value = 10 (alpha) + 20 (beta) + 5 (host_profile) + 7 ("unified") = 42
    // left = 142, right = 242, sum = 384
    let sum = left_side::left_value() + right_side::right_value();
    let _ = 1u8 / ((sum == 384) as u8);
}
