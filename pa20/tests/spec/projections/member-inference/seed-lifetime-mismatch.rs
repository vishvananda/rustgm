// The sole impl for `Phantom<_>` has `Value = u8`, which conflicts with the
// `u16` the caller requires: rustc reports E0271.
trait Seed<'de> {
    type Value;
    fn seed(self, input: &'de u8) -> Self::Value;
}
enum Maybe<U> {
    Some(U),
    None,
}
struct Phantom<U>(Maybe<U>);
impl<'de, U> Seed<'de> for Phantom<U> {
    type Value = u8;
    fn seed(self, input: &'de u8) -> u8 {
        *input
    }
}
fn from_seed<'a, S, T>(input: &'a u8, seed: S) -> T
where
    S: Seed<'a, Value = T>,
{
    seed.seed(input)
}
fn main() {
    let wide = from_seed::<_, u16>(&7, Phantom(Maybe::None));
    let _ = wide;
}
