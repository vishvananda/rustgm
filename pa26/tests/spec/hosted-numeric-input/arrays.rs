trait Read {
    fn read(&self, i: usize) -> usize;
}
impl Read for usize {
    fn read(&self, i: usize) -> usize {
        self + i
    }
}
macro_rules! fetch {
    ($load:expr) => {
        [$load(1), $load(3), $load(5), $load(7)]
    };
}
fn collect(buffer: impl Read, stride: usize) -> [usize; 4] {
    let base = 3usize;
    fetch!(|index| buffer.read(base + stride * index))
}
fn main() {
    assert_eq!(collect(4, 2), [9, 13, 17, 21]);
}
