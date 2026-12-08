fn main() {
    let mut text = "alpha";
    let test = || match text {
        "alpha" => true,
        _ => false,
    };
    text = "beta";
    let _ = test();
}
