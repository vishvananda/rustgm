fn require(ok: bool) {
    if !ok {
        let zero = 0u8;
        let _ = 1 / zero;
    }
}

fn main() {
    let mut text = "alpha";
    let classify = || match text {
        "alpha" => 13,
        "beta" => 23,
        _ => 0,
    };
    require(classify() == 13);
    text = "beta";
    let test = move || if let "beta" = text { 29 } else { 0 };
    require(test() == 29);
}
