struct Text<'a>(&'a u8);
enum Value<T> { Some(T), Absent }
trait Convert<T> {}
trait Transform<T, U> {}
struct ByValue;
impl<'a, R: Convert<Text<'a>>> Transform<Text<'a>, R> for ByValue {}
fn map<T, R, F: Transform<T, R>>(_: &mut Value<T>, _: F) -> R { loop {} }
fn shorten<'b: 'a, 'a, R: Convert<Text<'a>>>(v: &mut Value<Text<'b>>) -> R {
    map(v, ByValue)
}
fn main() {}
