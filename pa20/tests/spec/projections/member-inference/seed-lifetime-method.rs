// ron's `self.from_bytes_seed(s, PhantomData)`: a method whose seed bound
// names the method's lifetime selects the sole impl for `Phantom<_>`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Load<'de>: Sized {
    fn load(input: &'de [u8]) -> Self;
}
impl<'de> Load<'de> for u8 {
    fn load(input: &'de [u8]) -> u8 {
        input[0]
    }
}
impl<'de> Load<'de> for &'de [u8] {
    fn load(input: &'de [u8]) -> &'de [u8] {
        input
    }
}
trait Seed<'de> {
    type Value;
    fn seed(self, input: &'de [u8]) -> Self::Value;
}
enum Maybe<U> {
    Some(U),
    None,
}
struct Phantom<U>(Maybe<U>);
impl<'de, U: Load<'de>> Seed<'de> for Phantom<U> {
    type Value = U;
    fn seed(self, input: &'de [u8]) -> U {
        U::load(input)
    }
}
struct Options;
impl Options {
    fn from_bytes_seed<'a, S, T>(&self, bytes: &'a [u8], seed: S) -> T
    where
        S: Seed<'a, Value = T>,
    {
        seed.seed(bytes)
    }
    fn from_bytes<'a, T: Load<'a>>(&self, bytes: &'a [u8]) -> T {
        self.from_bytes_seed(bytes, Phantom(Maybe::None))
    }
}
fn main() {
    let options = Options;
    let bytes = [4u8, 5, 6];
    let first: u8 = options.from_bytes(&bytes);
    let rest: &[u8] = options.from_bytes(&bytes);
    check(first == 4);
    check(rest[2] == 6);
    let fixed = options.from_bytes_seed(&bytes, Phantom(Maybe::Some(0u8)));
    check(fixed == 4);
}
