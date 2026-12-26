mod hidden {
    pub trait AbsDiffEq {
        type Epsilon;
        fn default_epsilon() -> Self::Epsilon;
    }
    pub trait RelativeEq: AbsDiffEq {}
}

pub trait ComplexField {
    type RealField: RealField;
}

pub trait RealField: ComplexField<RealField = Self> + hidden::RelativeEq<Epsilon = Self> {}

impl hidden::AbsDiffEq for u32 {
    type Epsilon = u32;
    fn default_epsilon() -> u32 { 3 }
}
impl hidden::RelativeEq for u32 {}
impl ComplexField for u32 {
    type RealField = u32;
}
impl RealField for u32 {}

fn eps<T: RealField>() -> T {
    T::RealField::default_epsilon()
}

trait Pod {}
impl Pod for u8 {}
impl Pod for u16 {}

fn cast_slice<A: Pod, B: Pod>(_a: &[A]) -> &[B] {
    &[]
}

fn into_bytes(vec: Vec<u16>) -> Vec<u8> {
    cast_slice(&vec).to_owned()
}

#[cfg(unconstrained_cast)]
fn bad_unconstrained(vec: Vec<u16>) {
    let _ = cast_slice(&vec).to_owned();
}

struct TagA;
struct TagB;
trait IsA {}
impl IsA for TagA {}
struct Wrap<T>(T);

impl<T: IsA> Wrap<T> {
    fn code(&self) -> u8 { 10 }
}
impl Wrap<TagB> {
    fn code(&self) -> u8 { 20 }
}

#[cfg(duplicate_inherent)]
mod dup {
    trait Marker {}
    struct Tag;
    impl Marker for Tag {}
    struct Dup<T>(T);
    impl<T: Marker> Dup<T> {
        fn foo(&self) -> u8 { 1 }
    }
    impl Dup<Tag> {
        fn foo(&self) -> u8 { 2 }
    }
}

fn main() {
    let e = eps::<u32>();
    let bytes = into_bytes(vec![1u16, 2]);
    let s = Wrap(TagA).code() + Wrap(TagB).code();
    println!("{} {} {}", e, bytes.len(), s);
}
