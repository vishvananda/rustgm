// serde's `impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for PhantomData<T>`
// as ron calls it: `Phantom(Maybe::None)` leaves `U` open, the sole impl whose
// self type matches `Phantom<_>` is selected, and `Value = T` fixes `U = T`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Load<'de>: Sized {
    fn load(input: &'de u8) -> Self;
}
impl<'de> Load<'de> for u8 {
    fn load(input: &'de u8) -> u8 {
        *input
    }
}
impl<'de> Load<'de> for u16 {
    fn load(input: &'de u8) -> u16 {
        *input as u16 + 256
    }
}
trait Seed<'de> {
    type Value;
    fn seed(self, input: &'de u8) -> Self::Value;
}
enum Maybe<U> {
    Some(U),
    None,
}
struct Phantom<U>(Maybe<U>);
impl<'de, U: Load<'de>> Seed<'de> for Phantom<U> {
    type Value = U;
    fn seed(self, input: &'de u8) -> U {
        U::load(input)
    }
}
fn from_seed<'a, S, T>(input: &'a u8, seed: S) -> T
where
    S: Seed<'a, Value = T>,
{
    seed.seed(input)
}
// Both `Load` impls stay candidates for `U` until the equality fixes it.
fn from<'a, T: Load<'a>>(input: &'a u8) -> T {
    from_seed(input, Phantom(Maybe::None))
}
fn main() {
    let byte: u8 = from(&7);
    let wide: u16 = from(&7);
    check(byte == 7);
    check(wide == 263);
    let direct: u16 = from_seed(&9, Phantom(Maybe::None));
    check(direct == 265);
    let fixed = from_seed(&9, Phantom(Maybe::Some(0u8)));
    check(fixed == 9);
}
