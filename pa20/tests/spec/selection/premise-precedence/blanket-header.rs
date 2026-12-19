// A caller premise outranks a blanket implementation of the same trait.
// `Serde::<A>::try_convert(attribute)` leaves the trait argument open until
// the operand is checked. The premise must fix it, so the result is the
// premise's `Problem`, not the blanket header's `Never`, as for ts-rs's
// `Serde::<A>::try_from(attr)` beside core's
// `impl<T, U: Into<T>> TryFrom<U> for T`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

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

impl TryConvert<&Attribute> for Serde<u8> {
    type Error = Problem;
    fn try_convert(attribute: &Attribute) -> Res<Self, Problem> {
        if attribute.0 > 0 {
            Res::Ok(Serde(attribute.0))
        } else {
            Res::Err(Problem(9))
        }
    }
}

impl TryConvert<&Attribute> for Serde<u16> {
    type Error = Problem;
    fn try_convert(attribute: &Attribute) -> Res<Self, Problem> {
        Res::Ok(Serde(attribute.0 as u16 * 2))
    }
}

fn parse<'a, A>(attribute: &'a Attribute) -> u8
where
    Serde<A>: TryConvert<&'a Attribute, Error = Problem>,
{
    match Serde::<A>::try_convert(attribute) {
        Res::Ok(_) => 1,
        Res::Err(problem) => problem.0,
    }
}

// The premise also fixes the argument of a forwarded call.
fn parse_twice<'a, A>(first: &'a Attribute, second: &'a Attribute) -> u8
where
    Serde<A>: TryConvert<&'a Attribute, Error = Problem>,
{
    let errors = match Serde::<A>::try_convert(first) {
        Res::Ok(_) => 0,
        Res::Err(problem) => problem.0,
    };
    errors + parse::<A>(second)
}

// A premise without an equality still selects the result definition.
fn width<'a, A>(attribute: &'a Attribute) -> u16
where
    Serde<A>: TryConvert<&'a Attribute>,
    u16: FromValue<A>,
{
    match Serde::<A>::try_convert(attribute) {
        Res::Ok(serde) => u16::from_value(serde.0),
        Res::Err(_) => 0,
    }
}

impl FromValue<u8> for u16 {
    fn from_value(value: u8) -> u16 {
        value as u16
    }
}

impl FromValue<u16> for u16 {
    fn from_value(value: u16) -> u16 {
        value
    }
}

fn main() {
    check(parse::<u8>(&Attribute(3)) == 1);
    check(parse::<u8>(&Attribute(0)) == 9);
    check(parse::<u16>(&Attribute(0)) == 1);
    check(parse_twice::<u8>(&Attribute(0), &Attribute(0)) == 18);
    check(width::<u8>(&Attribute(5)) == 5);
    check(width::<u16>(&Attribute(5)) == 10);
}
