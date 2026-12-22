trait Pick<T> {
    type Output;
    fn pick(&self, values: T) -> Self::Output;
}

struct Second;

impl Pick<&'static [u8]> for Second {
    type Output = u8;

    fn pick(&self, values: &'static [u8]) -> u8 {
        values[1]
    }
}

fn reader() -> impl Pick<&'static [u8], Output = u8> {
    Second
}

fn main() {
    let _ = 1 / ((reader().pick(&[4, 9]) == 9) as u8);
}
