// The caller premise fixes the trait argument as `&'a Attribute`, so the
// `u8` operand mismatches even though the blanket header would accept it.
enum Res<T, E> {
    Ok(T),
    Err(E),
}

enum Never {}

trait IntoValue<T> {
    fn into_value(self) -> T;
}

trait FromValue<T> {
    fn from_value(value: T) -> Self;
}

impl<T, U: FromValue<T>> IntoValue<U> for T {
    fn into_value(self) -> U {
        U::from_value(self)
    }
}

trait TryConvert<T>: Sized {
    type Error;
    fn try_convert(value: T) -> Res<Self, Self::Error>;
}

impl<T, U: IntoValue<T>> TryConvert<U> for T {
    type Error = Never;
    fn try_convert(value: U) -> Res<T, Never> {
        Res::Ok(value.into_value())
    }
}

struct Attribute(u8);

struct Problem(u8);

struct Serde<T>(T);

impl<A> FromValue<u8> for Serde<A> {
    fn from_value(_: u8) -> Self {
        loop {}
    }
}

fn parse<'a, A>(_attribute: &'a Attribute) -> u8
where
    Serde<A>: TryConvert<&'a Attribute, Error = Problem>,
{
    match Serde::<A>::try_convert(5u8) {
        Res::Ok(_) => 1,
        Res::Err(problem) => problem.0,
    }
}

fn main() {}
