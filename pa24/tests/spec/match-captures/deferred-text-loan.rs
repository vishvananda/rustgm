fn main() {
    let mut text = "alpha";
    let test = || matches!(text, "alpha");
    text = "beta";
    let _ = test();
}
