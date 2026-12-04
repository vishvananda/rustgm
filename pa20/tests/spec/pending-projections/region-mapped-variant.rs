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
trait Deser<'de>: Sized {
    fn make() -> Self;
}
trait VariantAccess<'de> {
    type Error;
    fn unit_variant(self) -> Res<(), Self::Error>;
}
trait EnumAccess<'de>: Sized {
    type Error;
    type Variant: VariantAccess<'de, Error = Self::Error>;
    fn variant<V: Deser<'de>>(self) -> Res<(V, Self::Variant), Self::Error>;
}
// serde's derived `visit_enum`: the variant's access type is a projection
// whose own error is equal to `A::Error`. The method call copies it under the
// body's regions, and that copy needs its own normal form.
fn visit_enum<'de, F: Deser<'de>, A: EnumAccess<'de>>(data: A) -> Res<F, A::Error> {
    let (variant, variant_access) = match data.variant() {
        Res::Ok(v) => v,
        Res::Err(e) => return Res::Err(e),
    };
    match variant_access.unit_variant() {
        Res::Ok(v) => v,
        Res::Err(e) => return Res::Err(e),
    };
    Res::Ok(variant)
}
impl<'de> Deser<'de> for u8 {
    fn make() -> u8 {
        4
    }
}
struct Access<'a>(&'a u8);
struct Variant<'a>(&'a u8);
impl<'de> VariantAccess<'de> for Variant<'de> {
    type Error = u16;
    fn unit_variant(self) -> Res<(), u16> {
        if *self.0 == 0 { Res::Err(9) } else { Res::Ok(()) }
    }
}
impl<'de> EnumAccess<'de> for Access<'de> {
    type Error = u16;
    type Variant = Variant<'de>;
    fn variant<V: Deser<'de>>(self) -> Res<(V, Variant<'de>), u16> {
        Res::Ok((V::make(), Variant(self.0)))
    }
}
fn code(r: Res<u8, u16>) -> u16 {
    match r {
        Res::Ok(v) => v as u16,
        Res::Err(e) => e + 10,
    }
}
fn main() {
    let one = 1u8;
    let zero = 0u8;
    check(code(visit_enum(Access(&one))) == 4);
    check(code(visit_enum(Access(&zero))) == 19);
}
