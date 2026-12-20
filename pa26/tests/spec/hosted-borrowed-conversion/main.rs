struct Source(u8);
struct Value(u8);
struct Failure;
impl TryFrom<&Source> for Value {
    type Error = Failure;
    fn try_from(source: &Source) -> Result<Self, Self::Error> {
        if source.0 == 0 {
            Err(Failure)
        } else {
            Ok(Value(source.0))
        }
    }
}

fn convert<A, B, E>(source: &A) -> Result<B, Failure>
where
    B: for<'a> TryFrom<&'a A, Error = E>,
    Failure: From<E>,
{
    let value = B::try_from(source)?;
    Ok(value)
}

fn main() {
    let result: Result<Value, _> = convert(&Source(9));
    if let Ok(value) = result {
        println!("{}", value.0);
    }
    println!("{}", convert::<_, Value, _>(&Source(0)).is_err());
    #[cfg(wrong)]
    let _: Result<Value, _> = convert(&3u8);
}
