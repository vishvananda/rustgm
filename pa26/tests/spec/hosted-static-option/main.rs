fn different(x: &str, other: Option<&'static str>) -> bool { (Some(x),) != (other,) }
fn main() {
    let text = String::from("map");
    assert!(different(&text, None));
    assert!(!different(&text, Some("map")));
}
