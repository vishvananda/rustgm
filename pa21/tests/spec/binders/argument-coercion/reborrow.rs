trait Inspect<T> {
    fn inspect(&self, value: T) -> u8;
}

struct Identity;

impl<'a> Inspect<&'a u8> for Identity {
    fn inspect(&self, value: &'a u8) -> u8 {
        *value
    }
}

fn check<I: for<'a> Inspect<&'a u8>>(reader: I) -> u8 {
    let mut value = 9;
    let n = reader.inspect(&mut value);
    value = 2;
    n + reader.inspect(&mut value)
}

fn main() {
    let _ = 1 / ((check(Identity) == 11) as u8);
}
