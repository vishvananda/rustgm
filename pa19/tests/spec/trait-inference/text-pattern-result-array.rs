trait View<T: ?Sized> {
    fn view(&self) -> &T;
}
struct Flag(bool);
impl View<str> for Flag {
    fn view(&self) -> &str {
        if self.0 { "true" } else { "false" }
    }
}
impl View<[u8]> for Flag {
    fn view(&self) -> &[u8] {
        if self.0 { b"yes" } else { b"no" }
    }
}
fn parse(flag: &Flag) -> u8 {
    match flag.view() {
        b"yes" => 1,
        _ => 2,
    }
}
fn main() {}
