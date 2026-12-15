fn fail(value: u8) -> u8 {
    1 / value
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

#[derive(PartialEq, Eq)]
enum Record<T> {
    Empty,
    Tuple(T),
    Fields { field: T },
}

fn check_eq<T: Eq>(left: &T, right: &T) {
    check(left == right);
}

struct Field(u8);

impl PartialEq for Field {
    fn eq(&self, other: &Self) -> bool {
        self.0 % 2 == other.0 % 2
    }

    fn ne(&self, _: &Self) -> bool {
        let _ = fail(0);
        false
    }
}

impl Eq for Field {}

#[derive(PartialEq, Eq)]
struct Nested(Option<(Field, u16)>);

#[derive(PartialEq, Eq)]
struct LibraryField(Result<core::mem::ManuallyDrop<Field>, u8>);

#[repr(packed)]
#[derive(PartialEq, Eq)]
struct Packed(u8, u32);

#[derive(Eq)]
struct Manual(Field);

impl PartialEq for Manual {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

#[derive(PartialEq, Eq)]
struct Link<'a> {
    next: &'a Link<'a>,
}

fn recursive(left: &Link<'_>, right: &Link<'_>) -> bool {
    left == right
}

fn main() {
    check_eq(&Record::Tuple(7u8), &Record::Tuple(7u8));
    check(Record::Fields { field: 1u8 } != Record::Empty);
    check(Record::Tuple(0u8) != Record::Fields { field: 0u8 });
    check(Record::Tuple(1u8) != Record::Tuple(2u8));
    check_eq(&Nested(Some((Field(1), 7))), &Nested(Some((Field(3), 7))));
    check(Nested(Some((Field(1), 7))) != Nested(Some((Field(2), 7))));
    check(Nested(Some((Field(1), 7))) != Nested(None));
    let wrapped = |x| LibraryField(Ok(core::mem::ManuallyDrop::new(Field(x))));
    check_eq(&wrapped(1), &wrapped(3));
    check(wrapped(1) != LibraryField(Err(1)));
    check_eq(&Packed(1, 0x12345678), &Packed(1, 0x12345678));
    check(Packed(1, 0x12345678) != Packed(1, 0x12345679));
    check_eq(&Manual(Field(1)), &Manual(Field(3)));
    let _compare: fn(&Link<'_>, &Link<'_>) -> bool = recursive;
}
