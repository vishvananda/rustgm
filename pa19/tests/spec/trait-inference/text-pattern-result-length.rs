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
impl View<[u8; 3]> for Flag {
    fn view(&self) -> &[u8; 3] {
        b"yes"
    }
}
fn parse(flag: &Flag) -> u8 {
    match flag.view() {
        b"yes" => 1,
        b"no" => 2,
        _ => 3,
    }
}
fn main() {}
