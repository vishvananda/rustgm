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
    // No `Error = Self::Error`: the variant's error is another type.
    type Variant: VariantAccess<'de>;
    fn variant<V: Deser<'de>>(self) -> Res<(V, Self::Variant), Self::Error>;
}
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
fn main() {}
