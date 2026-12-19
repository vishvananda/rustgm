// Two impls match `Phantom<_>`. The equality `Value = u8` does not choose
// between them: rustc reports E0283.
trait Seed<'de> {
    type Value;
    fn seed(self, input: &'de u8) -> Self::Value;
}
enum Maybe<U> {
    Some(U),
    None,
}
struct Phantom<U>(Maybe<U>);
impl<'de> Seed<'de> for Phantom<u8> {
    type Value = u8;
    fn seed(self, input: &'de u8) -> u8 {
        *input
    }
}
impl<'de> Seed<'de> for Phantom<u16> {
    type Value = u16;
    fn seed(self, input: &'de u8) -> u16 {
        *input as u16
    }
}
fn from_seed<'a, S, T>(input: &'a u8, seed: S) -> T
where
    S: Seed<'a, Value = T>,
{
    seed.seed(input)
}
fn main() {
    let byte: u8 = from_seed(&7, Phantom(Maybe::None));
    let _ = byte;
}
