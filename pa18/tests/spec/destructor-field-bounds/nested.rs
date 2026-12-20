struct Marker<T>(T);
struct Guard<'a, R, T> {
    owner: &'a R,
    slot: Marker<Marker<&'a mut T>>,
}
impl<'a, R: 'a, T: 'a> Drop for Guard<'a, R, T> {
    fn drop(&mut self) {
        let _ = self.owner;
    }
}
fn main() {
    let mut n = 42u8;
    {
        let owner = 1;
        let _g = Guard {
            owner: &owner,
            slot: Marker(Marker(&mut n)),
        };
    }
    if n != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
