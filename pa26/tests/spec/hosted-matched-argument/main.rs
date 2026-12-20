struct Args {
    word: String,
}
trait Arg<'a> {
    type Output;
    fn get(value: &'a str) -> Self::Output;
}
impl<'a> Arg<'a> for &str {
    type Output = &'a str;
    fn get(value: &'a str) -> Self::Output {
        value
    }
}
impl<'a, T: Arg<'a>> Arg<'a> for Option<T> {
    type Output = Option<T::Output>;
    fn get(value: &'a str) -> Self::Output {
        Some(T::get(value))
    }
}
impl Args {
    fn read<'a, T>(&'a self, _key: &'a str) -> Result<T, ()>
    where
        T: Arg<'a, Output = T>,
    {
        Ok(T::get(&self.word))
    }
}
macro_rules! ok {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return Err(e),
        }
    };
}
fn check(args: Args) -> Result<u32, ()> {
    #[cfg(not(escape))]
    let yes = matches!(ok!(args.read("by")), Some("value"));
    #[cfg(escape)]
    let yes = matches!(ok!(args.read::<Option<&'static str>>("by")), Some("value"));
    Ok(if yes { 40 } else { 2 })
}
fn main() {
    let same = check(Args {
        word: String::from("value"),
    })
    .unwrap();
    let different = check(Args {
        word: String::from("other"),
    })
    .unwrap();
    println!("{}", same + different);
}
