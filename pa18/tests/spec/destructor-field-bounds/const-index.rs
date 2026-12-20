struct Marker<T>(T);
struct Guard<'a, const N: usize, T> {
    owner: [u8; N],
    slot: Marker<&'a mut T>,
}
impl<'a, T: 'a, const N: usize> Drop for Guard<'a, N, T> {
    fn drop(&mut self) {
        let _ = self.owner;
    }
}
fn main() {
    let mut n = 42u8;
    {
        let owner = [1];
        let _g = Guard {
            owner: owner,
            slot: Marker(&mut n),
        };
    }
    if n != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
