trait Pick<T> {
    fn pick(&self) -> T;
}
struct Flag(bool);
impl Pick<&'static [u8; 3]> for Flag {
    fn pick(&self) -> &'static [u8; 3] {
        b"yes"
    }
}
impl Pick<u8> for Flag {
    fn pick(&self) -> u8 {
        1
    }
}
fn parse(flag: &Flag) -> u8 {
    match flag.pick() {
        b"yes" => 1,
        _ => 2,
    }
}
fn main() {}
