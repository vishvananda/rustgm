trait Read<T> {
    fn read(&self, input: T) -> u8;
}

struct First;

impl Read<&'static [u8]> for First {
    fn read(&self, input: &'static [u8]) -> u8 {
        input[0]
    }
}

fn check<R: Read<&'static [u8]>>(r: R) -> u8 {
    r.read(&[3, 2]) + Read::read(&r, &[4])
}

fn main() {
    let _ = 1 / ((check(First) == 7) as u8);
}
