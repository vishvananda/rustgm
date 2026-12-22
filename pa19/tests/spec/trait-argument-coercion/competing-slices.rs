trait Read<T> {
    fn read(&self, input: T) -> u8;
}

fn check<R: Read<&'static [u8]> + Read<&'static [u16]>>(r: R) -> u8 {
    r.read(&[3u8, 2])
}

fn main() {}
